use super::*;
use windows_sys::Win32::UI::Controls::{DRAWITEMSTRUCT,ODS_SELECTED,ODS_FOCUS};
use crate::live::number;
use serde_json::{json, Value};
use std::collections::HashMap;
pub const OPEN: u32 = WM_APP + 191;
pub const TIMER: usize = crate::timer_ids::NOTICE;

pub use crate::notice_data::Prefs;
pub fn preview(chat:i64,text:&str)->String{
    crate::preview_privacy::redact(chat,0,text,text).chars().take(100).collect()
}
use crate::notice_data::{self,Decision,Target,Topic};
use std::time::{Duration,Instant};
pub const DISMISS:u32=WM_APP+194;
#[link(name="user32")]extern "system"{fn MessageBeep(utype:u32)->i32;}
#[link(name="winmm")]extern "system"{fn PlaySoundW(sound:*const u16,module:HMODULE,flags:u32)->i32;}
const STACK:usize=3;
const QUEUE:usize=32;const TRAY_PENDING:usize=128;const TRAY_QUEUE:usize=512;
#[derive(Clone)]struct Entry{
    group:i64,id:i64,target:Target,settings_chat:i64,server_preview:bool,sensitive:bool,silent:bool,popup:bool,generic:bool,sound_id:i64,native:bool,call:i32,missed:bool,
    sender:i64,sender_chat:bool,body:String,at:Instant,
}
#[derive(Clone,Debug,PartialEq,Eq)]pub(crate) struct Face{pub(crate) background:Option<String>,test:bool,chat:i64,topic:Topic,quiet:bool,target:Target,generic:bool,call:i32,count:usize,title:String,sender:String,body:String,details:bool,keys:Vec<(i64,i64)>}
impl Face {
    pub(crate) fn background(token:String,title:String,count:usize)->Self{
        Self{background:Some(token),test:false,chat:0,topic:Topic::Main,quiet:false,target:Target{chat:0,message:0,topic:Topic::Main},generic:true,call:0,count,title,sender:String::new(),body:"Новое событие в другом аккаунте".into(),details:false,keys:vec![]}
    }
}

#[cfg(test)]
mod quick_reply_tests {
    use super::*;

    fn pending(profile: String, topic: Topic) -> QuickReply {
        QuickReply {
            token: 11,
            profile,
            me: 71,
            target: Target { chat: 91, message: 10007, topic },
            phase: 1,
            until: Instant::now()+Duration::from_secs(30),
            text: Some("Ответ 👩‍💻\nещё строка".into()),
            title: "Тест".into(),
            chat_kind: String::new(),
            allowed: true,
        }
    }

    #[test]
    fn exact_route_keeps_reply_topic_and_whole_text() {
        let q = pending("one".into(), Topic::Forum(17));
        let v = q.recovery().unwrap();
        assert_eq!(v["text"], "Ответ 👩‍💻\nещё строка");
        assert_eq!(v["topic"],17);
        assert_eq!(v["reply"],10007);
        let route = &v["format"]["_hadal_send_route"];
        assert_eq!(route["display"],17);
        assert_eq!(route["target"]["forum_topic_id"],17);
        let thread = pending("one".into(), Topic::Thread(50001)).recovery().unwrap();
        assert_eq!(thread["format"]["_hadal_send_route"]["target"]["message_thread_id"],50001);
        assert!(pending("one".into(),Topic::Saved(22)).recovery().is_none());
    }

    #[test]
    #[ignore="explicit hidden native session, no Telegram or clipboard access"]
    fn lock_parks_a_confirmed_reply_once_in_its_own_profile_without_sending() {
        unsafe {
            let _apartment = accessibility::Apartment::new();
            let _graphics = rich_layout::ThreadGraphics;
            let a = crate::create().unwrap();
            let (mut session, commands, _events) = network::memory_session();
            session.profile.bot = false;
            let profile = session.profile.id.clone();
            a.session.replace(Some(session));
            a.resume.borrow_mut().loaded = true;
            a.model.borrow_mut().me = 71;
            let event = json!({"@type":"chat","id":91,"type":{"@type":"chatTypePrivate"},
                "has_protected_content":false,"message_auto_delete_time":0});
            a.banner.rules.borrow_mut().event(&event, Instant::now());
            a.banner.quick_reply.replace(Some(pending(profile.clone(), Topic::Main)));
            assert!(a.quick_reply_snapshot().unwrap()["failed"].is_null());
            a.locked.set(true);
            a.interrupt_quick_reply();
            a.interrupt_quick_reply();
            a.banner.quick_reply.replace(Some(pending("different".into(), Topic::Main)));
            a.interrupt_quick_reply();
            a.banner.rules.borrow_mut().event(&json!({"@type":"updateChatHasProtectedContent",
                "chat_id":91,"has_protected_content":true}),Instant::now());
            a.banner.quick_reply.replace(Some(pending(profile, Topic::Main)));
            a.interrupt_quick_reply();
            assert!(a.quick_reply_snapshot().is_none());
            assert_eq!(a.resume.borrow().recover.len(),1);
            assert_eq!(a.resume.borrow().recover[0]["failed"],true);
            assert!(a.resume.borrow().quick_unseen);
            assert!(!commands.try_iter().any(|q|q["@type"]=="sendMessage"));
            a.session.take();
            DestroyWindow(a.hwnd);
        }
    }
}
struct PaintData{owner:HWND,token:usize,face:Face,fonts:Fonts}
#[derive(Clone,Copy,Debug,PartialEq,Eq)]struct Placement{rect:[i32;4],dpi:i32,theme:(u32,u32),text_scale:u16}
struct Window{hwnd:HWND,data:Box<PaintData>,placement:Placement}
struct SoundRequest{token:u64,group:i64,id:i64,sound:i64,file:i64,until:Instant,job:Option<crate::tgs::codec::PlaybackJob>}
struct QuickReply{token:u64,profile:String,me:i64,target:Target,phase:u8,until:Instant,text:Option<String>,title:String,chat_kind:String,allowed:bool}
impl Drop for QuickReply{fn drop(&mut self){if let Some(mut text)=self.text.take(){config::wipe(&mut text);}}}
impl QuickReply {
    fn recovery(&self) -> Option<Value> {
        let t = self.target;
        let (display,target) = match t.topic {
            Topic::Main => (0,Value::Null),
            Topic::Forum(id) => (id,json!({"@type":"messageTopicForum","forum_topic_id":id})),
            Topic::Thread(id) => (0,json!({"@type":"messageTopicThread","message_thread_id":id})),
            Topic::Saved(_) => return None,
        };
        let text = self.text.as_ref()?;
        Some(json!({"chat":t.chat,"topic":display,"text":text,"reply":t.message,
            "quick_unseen":true,"failed":true,"format":{"text":text,"entities":[],
            "_hadal_send_route":{"chat":t.chat,"display":display,"target":target}}}))
    }
}
struct NativeRow{token:String,profile:String,entry:Entry,created:Instant,expires:Instant,details:bool}
struct PlayingSound{_temp:std::sync::Arc<crate::paste::Temporary>,group:i64,id:i64,until:Instant}
#[derive(Clone)]struct Route{token:u64,profile:String,target:Target,phase:u8,at:Instant}
#[derive(Default)]struct NoticeStats{received:Cell<u64>,visible:Cell<u64>,local:Cell<u64>,denied:Cell<u64>,expired:Cell<u64>,admitted:Cell<u64>,os_failed:Cell<u64>,os_shown:Cell<u64>,ring:RefCell<std::collections::VecDeque<(&'static str,Instant)>>}
fn bump(v:&Cell<u64>){v.set(v.get().saturating_add(1));}
#[derive(Default)]pub struct Banner{
    stats:NoticeStats,
    pub tray:crate::tray::State,
    pub(crate) session_locked:Cell<bool>,
    last_signal:Cell<Option<Instant>>,
    sound_request:RefCell<Option<SoundRequest>>,playing_sound:RefCell<Option<PlayingSound>>,
    seen:RefCell<std::collections::VecDeque<(i64,i64)>>,
    center:RefCell<notice_data::CenterLedger>,center_loaded:Cell<bool>,center_dirty:Cell<bool>,center_snapshot:RefCell<Option<std::collections::BTreeMap<notice_data::NoticeKey,Target>>>,center_until:Cell<Option<Instant>>,last_os_check:Cell<Option<Instant>>,
    native_rows:RefCell<Vec<NativeRow>>,native_registered:Cell<bool>,test_token:RefCell<Option<String>>,test_popup:Cell<Option<Instant>>,quick_reply:RefCell<Option<QuickReply>>,
    rules:RefCell<notice_data::Rules>,pending:RefCell<Vec<Entry>>,shown:RefCell<Vec<Entry>>,tray_rows:RefCell<Vec<Entry>>,windows:RefCell<Vec<Window>>,
    requests:RefCell<HashMap<String,Instant>>,route:RefCell<Option<Route>>,serial:Cell<u64>,tray_clear_before:Cell<Option<Instant>>,tray_cleared:RefCell<std::collections::BTreeSet<(i64,i64)>>,
}
fn pending_ttl()->Duration{Duration::from_secs(60)}
impl Entry{fn metadata(&self)->Self{Self{group:self.group,id:self.id,target:self.target,settings_chat:self.settings_chat,server_preview:false,sensitive:self.sensitive,silent:self.silent,popup:false,generic:self.generic,sound_id:if self.call>0{self.sound_id}else{0},native:false,call:self.call,missed:self.missed,sender:0,sender_chat:false,body:String::new(),at:self.at}}}
fn local_minute() -> u16 {
    unsafe {
        let mut t: SYSTEMTIME = zeroed();
        GetLocalTime(&mut t);
        crate::notice_data::week_minute(t.wDayOfWeek, t.wHour, t.wMinute)
    }
}
impl Banner{fn next(&self)->u64{let n=self.serial.get().wrapping_add(1).max(1);self.serial.set(n);n}}
const BUTTON_OPEN:i32=811;
const BUTTON_CLOSE:i32=812;
#[derive(Clone,Copy)]struct BannerLayout{header:RECT,avatar:RECT,title:RECT,body:RECT,open:RECT,close:RECT}
fn banner_layout(w:i32,h:i32,dpi:i32,text:u16)->BannerLayout{
    let s=|n|scale(n,dpi);let line=|n|s((n*i32::from(text)+50)/100);
    let pad=s(14);let gap=s(8);let button_h=line(29).max(s(30));let button_y=(h-pad-button_h).max(pad);
    let split=(w-gap)/2;let narrow=w<s(255);
    let title_y=pad+line(20);let body_y=title_y+line(22);
    let left=if narrow{pad}else{s(60)};
    BannerLayout{
        header:RECT{left:pad,top:pad/2,right:w-pad,bottom:title_y},
        avatar:if narrow{RECT{left:0,top:0,right:0,bottom:0}}else{RECT{left:pad,top:title_y,right:s(48),bottom:title_y+s(36)}},
        title:RECT{left,top:title_y,right:w-pad,bottom:body_y},
        body:RECT{left,top:body_y,right:w-pad,bottom:(button_y-gap).max(body_y)},
        open:RECT{left:pad,top:button_y,right:split,bottom:button_y+button_h},
        close:RECT{left:split+gap,top:button_y,right:w-pad,bottom:button_y+button_h},
    }
}
fn banner_size(dpi:i32,text:u16)->(i32,i32){
    let logical_h=16+((20+22+40+29)*i32::from(text)+50)/100+2*12+7;
    (scale((348*i32::from(text)/100).clamp(348,440),dpi),scale(logical_h.max(150),dpi))
}
unsafe fn banner_button(owner:HWND,id:i32,text:&str,r:RECT)->HWND{
    let button=CreateWindowExW(0,w!("BUTTON"),accounts::wide(text).as_ptr(),WS_CHILD|WS_VISIBLE|WS_TABSTOP|BS_OWNERDRAW as u32,r.left,r.top,r.right-r.left,r.bottom-r.top,owner,id as HMENU,GetModuleHandleW(null()),null());
    if !button.is_null(){SetWindowSubclass(button,Some(banner_button_proc),1,0);}
    button
}
unsafe extern "system" fn banner_button_proc(hwnd:HWND,msg:u32,wp:usize,lp:isize,id:usize,_data:usize)->isize{
    match msg{
        WM_GETDLGCODE=>DLGC_WANTALLKEYS as isize,
        WM_KEYDOWN=>{let parent=GetParent(hwnd);match wp as u16{
            VK_TAB|VK_LEFT|VK_RIGHT=>{let other=if GetDlgCtrlID(hwnd)==BUTTON_OPEN{BUTTON_CLOSE}else{BUTTON_OPEN};SetFocus(GetDlgItem(parent,other));return 0}
            VK_RETURN=>{SendMessageW(hwnd,BM_CLICK,0,0);return 0}
            VK_ESCAPE=>{PostMessageW(parent,WM_COMMAND,BUTTON_CLOSE as usize,0);return 0}
            _=>{}
        }DefSubclassProc(hwnd,msg,wp,lp)},
        WM_CHAR if matches!(wp as u16,VK_RETURN|VK_ESCAPE|VK_TAB)=>0,
        WM_NCDESTROY=>{windows_sys::Win32::UI::Shell::RemoveWindowSubclass(hwnd,Some(banner_button_proc),id);DefSubclassProc(hwnd,msg,wp,lp)},
        _=>DefSubclassProc(hwnd,msg,wp,lp)
    }
}
unsafe extern "system" fn banner_proc(hwnd:HWND,msg:u32,wp:usize,lp:isize,id:usize,data:usize)->isize{
    let ptr=data as *const PaintData;if ptr.is_null(){return DefSubclassProc(hwnd,msg,wp,lp)}let v=&*ptr;
    match msg{
        WM_MOUSEACTIVATE=>MA_NOACTIVATE as isize,
        WM_COMMAND if (wp&0xffff)==BUTTON_OPEN as usize||(wp&0xffff)==BUTTON_CLOSE as usize=>{
            if (wp>>16)==BN_CLICKED as usize{PostMessageW(v.owner,if (wp&0xffff)==BUTTON_CLOSE as usize{DISMISS}else{OPEN},v.token,0);}0
        },
        WM_RBUTTONUP|WM_LBUTTONUP=>{PostMessageW(v.owner,if msg==WM_RBUTTONUP{DISMISS}else{OPEN},v.token,0);0},
        WM_PAINT=>{
            let mut ps:PAINTSTRUCT=zeroed();let dc=BeginPaint(hwnd,&mut ps);let r=client(hwnd);let dpi=GetDpiForWindow(hwnd).max(96)as i32;let face=&v.face;let fonts=&v.fonts;let b=banner_layout(r.right,r.bottom,dpi,crate::visual_system::text_scale());
            SetDCBrushColor(dc,rgb(0x232323));FillRect(dc,&r,GetStockObject(DC_BRUSH));SetDCBrushColor(dc,rgb(if crate::visual_system::high_contrast(){0xffffff}else{0x3f3f3f}));FrameRect(dc,&r,GetStockObject(DC_BRUSH));
            SetBkMode(dc,TRANSPARENT as i32);let old=SelectObject(dc,fonts.0[SUB]);let draw=|text:&str,mut area:RECT,font:usize,color:u32,flags:u32|{SelectObject(dc,fonts.0[font]);SetTextColor(dc,rgb(color));let text:Vec<u16>=text.encode_utf16().collect();if !text.is_empty()&&area.right>area.left&&area.bottom>area.top{DrawTextW(dc,text.as_ptr(),text.len()as i32,&mut area,flags|DT_NOPREFIX);}};
            let header=if face.count>1{format!("Hadal · {} сообщений",face.count)}else{"Hadal · Уведомление".into()};draw(&header,b.header,SUB,0xcacaca,DT_SINGLELINE|DT_END_ELLIPSIS|DT_VCENTER);
            if b.avatar.right>b.avatar.left{
                let brush=SelectObject(dc,GetStockObject(DC_BRUSH));let pen=SelectObject(dc,GetStockObject(NULL_PEN));SetDCBrushColor(dc,rgb(0x454545));Ellipse(dc,b.avatar.left,b.avatar.top,b.avatar.right,b.avatar.bottom);SelectObject(dc,pen);SelectObject(dc,brush);
                let letters=if face.details{crate::live::initials(&face.title)}else{"H".into()};draw(&letters,b.avatar,BOLD,0xf2f2f2,DT_SINGLELINE|DT_VCENTER|DT_CENTER);
            }
            draw(&face.title,b.title,BOLD,0xf2f2f2,DT_SINGLELINE|DT_END_ELLIPSIS|DT_VCENTER);
            let body=if face.sender.is_empty(){face.body.clone()}else{format!("{}: {}",face.sender,face.body)};draw(&body,b.body,SUB,0xdedede,DT_WORDBREAK|DT_END_ELLIPSIS|DT_EDITCONTROL);
            SelectObject(dc,old);EndPaint(hwnd,&ps);0
        },
        WM_DRAWITEM=>{
            let item=&*(lp as *const DRAWITEMSTRUCT);if !matches!(item.CtlID as i32,BUTTON_OPEN|BUTTON_CLOSE){return DefSubclassProc(hwnd,msg,wp,lp)}
            let dc=item.hDC;let saved=SaveDC(dc);let mut r=item.rcItem;let open=item.CtlID as i32==BUTTON_OPEN;let pressed=item.itemState&ODS_SELECTED!=0;
            let surface=if open{if pressed{0xbbbbbb}else{0xe7e7e7}}else if pressed{0x545454}else{0x343434};
            SetDCBrushColor(dc,rgb(0x232323));FillRect(dc,&r,GetStockObject(DC_BRUSH));
            SelectObject(dc,GetStockObject(DC_BRUSH));SelectObject(dc,GetStockObject(DC_PEN));SetDCBrushColor(dc,rgb(surface));SetDCPenColor(dc,rgb(if crate::visual_system::high_contrast(){0xffffff}else{surface}));
            let radius=scale(9,GetDpiForWindow(hwnd).max(96) as i32);RoundRect(dc,r.left,r.top,r.right,r.bottom,radius,radius);
            SetTextColor(dc,rgb(if open{crate::visual_system::on_accent(surface)}else{0xf2f2f2}));SetBkMode(dc,TRANSPARENT as i32);SelectObject(dc,v.fonts.0[SUB]);
            DrawTextW(dc,if open{w!("Открыть")}else{w!("Закрыть")},-1,&mut r,DT_SINGLELINE|DT_CENTER|DT_VCENTER|DT_NOPREFIX|DT_END_ELLIPSIS);
            if item.itemState&ODS_FOCUS!=0{InflateRect(&mut r,-4,-4);DrawFocusRect(dc,&r);}RestoreDC(dc,saved);1
        },
        WM_THEMECHANGED|WM_SETTINGCHANGE|WM_SYSCOLORCHANGE=>{RedrawWindow(hwnd,null(),null_mut(),RDW_INVALIDATE|RDW_ALLCHILDREN);0},
        WM_NCDESTROY=>{windows_sys::Win32::UI::Shell::RemoveWindowSubclass(hwnd,Some(banner_proc),id);DefSubclassProc(hwnd,msg,wp,lp)},
        _=>DefSubclassProc(hwnd,msg,wp,lp)
    }
}
impl App {
    fn notice_allowed(&self)->bool{let Ok(m)=self.model.try_borrow()else{return false};let Ok(r)=self.resume.try_borrow()else{return false};!self.account_ui.worker_failed.get()&&!self.locked.get()&&!self.banner.session_locked.get()&&m.ready&&!m.bot&&!m.stream&&!m.demo&&r.loaded&&r.notices.active()&&self.profile().is_some()}
    pub(crate) fn chat_muted(&self, chat: i64) -> bool {
        self.resume.try_borrow().is_ok_and(|r| r.notices.mode(chat) != 0)
            || self.banner.rules.try_borrow().is_ok_and(|r| r.muted(chat, Instant::now()))
    }

    pub unsafe fn sync_notices(&self){
        self.hide_notice();let r=self.resume.borrow();let mut m=self.model.borrow_mut();m.stream=r.notices.stream||self.reading_scene_active();let stream=m.stream;
        if stream{if let Ok(mut ui)=self.ui.try_borrow_mut(){ui.revealed.clear();ui.media_revealed.clear();}}
        let discard_center=r.loaded&&(!r.notices.enabled||!r.notices.system);
        let on=!m.bot&&m.ready&&r.notices.active()&&!stream&&!self.account_ui.worker_failed.get()&&!self.locked.get()&&!self.banner.session_locked.get();
        if !m.bot&&m.ready{self.send(json!({"@type":"setOption","name":"notification_group_count_max","value":{"@type":"optionValueInteger","value":if on{10}else{0}}}));}
        if on&&r.notices.system{let registered=std::env::current_exe().ok().is_some_and(|exe|crate::toast_shell::register(&exe).is_ok());if registered&&!self.banner.native_registered.replace(true){crate::toast_native::clear();}else if !registered{self.banner.native_registered.set(false);}}
        self.banner.tray.notice_enabled.set(r.loaded&&!m.bot&&m.ready&&r.notices.grouped_tray&&self.profile().is_some());drop(m);drop(r);
        self.pins_start();
        if discard_center&&!self.banner.center.borrow().rows.is_empty(){self.banner.center.borrow_mut().rows.clear();self.banner.center_dirty.set(true);self.notice_center_save();}if on{for scope in notice_data::Scope::ALL{self.send(notice_data::scope_request(scope));}}
        if stream{self.audio_stop();self.gallery_reconcile();self.transfer_cancel_exports();self.file_tip_hide();self.settings_tip_hide();}
        if on{self.center_restore();if !self.banner.native_rows.borrow().is_empty()||self.banner.center.borrow().rows.values().any(|r|r.restore)&&(self.banner.center_snapshot.borrow().is_some()||self.banner.center_until.get().is_some_and(|t|t>Instant::now())){SetTimer(self.hwnd,TIMER,1000,None);}}
        self.background_sync();self.tray_sync();self.tray_refresh(true);
    }
    pub(crate) fn notice_settings_status(&self,m:&Model,prefs:&Prefs)->String{
        if self.account_ui.worker_failed.get(){return "Telegram остановлен · переподключись".into()}
        if !m.ready{return "Нет активного аккаунта".into()}
        if m.stream||prefs.stream{return "Приостановлены: стрим-режим".into()}
        if !prefs.active(){return "Отключены в Hadal".into()}
        if prefs.only_selected&&prefs.count()==0{return "Выбранных чатов нет".into()}
        if prefs.quiet.is_some_and(|q|q.active(local_minute())){return "Сейчас тихие часы".into()}
        let mut state=0;let shell=unsafe{windows_sys::Win32::UI::Shell::SHQueryUserNotificationState(&mut state)}>=0&&state==windows_sys::Win32::UI::Shell::QUNS_ACCEPTS_NOTIFICATIONS;
        if !shell{return "Windows ограничивает показ баннеров".into()}
        if !m.connected{return "Ожидает подключения Telegram".into()}
        if !prefs.enabled{return "Только индикатор в трее".into()}
        "Включены · с учётом правил Telegram".into()
    }
    fn notice_stat(&self,kind:&'static str){
        if !self.resume.borrow().notices.diagnostic{return}
        let s=&self.banner.stats;let counter=match kind{"received"=>&s.received,"visible"=>&s.visible,"local"=>&s.local,"denied"=>&s.denied,"expired"=>&s.expired,"admitted"=>&s.admitted,"os_failed"=>&s.os_failed,"os_shown"=>&s.os_shown,_=>return};bump(counter);
        let mut ring=s.ring.borrow_mut();ring.push_back((kind,Instant::now()));while ring.len()>128{ring.pop_front();}
    }
    fn notice_stats_clear(&self){let s=&self.banner.stats;for c in [&s.received,&s.visible,&s.local,&s.denied,&s.expired,&s.admitted,&s.os_failed,&s.os_shown]{c.set(0);}s.ring.borrow_mut().clear();}
    pub(crate) unsafe fn notice_test(&self){
        if !self.notice_allowed(){self.alert("Сначала включи уведомления для активного аккаунта.");return}
        let Ok(token)=profiles::mcp_nonce()else{return};
        if let Some(old)=self.banner.test_token.borrow_mut().take(){crate::toast_native::remove(&old);}
        self.banner.test_popup.set(None);
        let mut state=0;let shell=windows_sys::Win32::UI::Shell::SHQueryUserNotificationState(&mut state)>=0&&state==windows_sys::Win32::UI::Shell::QUNS_ACCEPTS_NOTIFICATIONS;
        if self.resume.borrow().notices.system&&self.banner.native_registered.get(){
            match crate::toast_native::show(&token,"Hadal · тест уведомлений","Локальный проверочный сигнал. В Telegram ничего не отправлено.",true,false){
                crate::toast_native::ResultKind::Shown=>{self.banner.test_token.replace(Some(token));self.notice_stat("os_shown");},
                crate::toast_native::ResultKind::Disabled=>{self.notice_stat("os_failed");self.alert("Windows отключила уведомления Hadal. Проверь «Система → Уведомления».");return},
                crate::toast_native::ResultKind::Unavailable=>{self.notice_stat("os_failed");}
            }
        }
        if shell{self.banner.test_popup.set(Some(Instant::now()));self.notice_rebuild();self.notice_timer();}else{self.alert("Windows сейчас ограничивает показ баннеров. Тест не обходил это правило.");}
    }
    pub(crate) unsafe fn notice_diag_export(&self){
        if self.locked.get()||!self.resume.borrow().notices.diagnostic{return}
        let s=&self.banner.stats;let now=Instant::now();
        let data=json!({"version":env!("CARGO_PKG_VERSION"),"received":s.received.get(),"already_visible":s.visible.get(),"local_suppressed":s.local.get(),"server_denied":s.denied.get(),"expired":s.expired.get(),"admitted":s.admitted.get(),"os_shown":s.os_shown.get(),"os_failed":s.os_failed.get(),"recent":s.ring.borrow().iter().map(|(kind,at)|json!({"state":kind,"seconds_ago":now.saturating_duration_since(*at).as_secs()})).collect::<Vec<_>>()});
        if let Ok(bytes)=serde_json::to_string_pretty(&data){if file_ui::clipboard(self.hwnd,&bytes).is_ok(){self.alert("Обезличенный JSON скопирован. Передавай его только если сам хочешь.");}}
    }
    pub(crate) unsafe fn notice_diagnostics(&self){
        let s=&self.banner.stats;let status={let m=self.model.borrow();let r=self.resume.borrow();self.notice_settings_status(&m,&r.notices)};
        if !self.resume.borrow().notices.diagnostic{self.alert(&format!("{status}\n\nПодробная диагностика выключена. Включи её отдельно, если нужно собрать счётчики."));return}
        let body=format!("{status}\n\nС момента включения диагностики: новых событий {}\nПоказ разрешён: {}\nУже видны в клиенте: {}\nЛокальные ограничения: {}\nОтклонены правилами Telegram: {}\nИстекло ожидание проверки: {}\nОжидают проверки: {}\n\nДиагностика не содержит ID, имён и текстов. При полном выходе из Hadal уведомления не принимаются.",s.received.get(),s.admitted.get(),s.visible.get(),s.local.get(),s.denied.get(),s.expired.get(),self.banner.pending.borrow().len());
        self.alert(&body);
    }
    fn notice_pref_profile(&self)->Option<String>{if self.locked.get()||!self.resume.borrow().loaded{return None}let m=self.model.borrow();if !m.ready||m.bot||m.demo{return None}self.profile().map(|p|p.id)}
    unsafe fn notice_commit_prefs(&self,old:Prefs){
        let opted=match self.background_suspend_consent(){Ok(v)=>v,Err(_)=>{self.resume.borrow_mut().notices=old;self.alert("Не удалось обновить настройки фонового аккаунта.");return}};
        let saved=self.resume.borrow().loaded&&self.checkpoint().is_ok();
        if !saved{self.resume.borrow_mut().notices=old;}
        if opted&&self.background_restore_consent().is_err(){self.alert("Фоновые уведомления этого аккаунта отключены: разрешение не удалось сохранить. Их можно включить заново.");}
        if !saved{self.alert("Не удалось сохранить настройки уведомлений.");return}
        self.sync_notices();self.redraw();
    }
    pub unsafe fn notice_pref(&self,action:usize,chat:Option<i64>){
        if self.notice_pref_profile().is_none()&&!(action==407&&!self.locked.get()&&self.resume.borrow().loaded&&self.profile().is_some()){return}if action==419{self.notice_quiet_menu();return}if action==422{self.notice_selected_menu();return}if action==476{self.notice_duration_menu();return}
        let old=self.resume.borrow().notices.clone();let changed={let mut r=self.resume.borrow_mut();let n=&mut r.notices;match action{
            406=>{n.enabled=!n.enabled;true},407=>{n.stream=!n.stream;true},418=>{n.content=!n.content;true},420=>{n.only_selected=!n.only_selected;true},421=>{n.grouped_tray=!n.grouped_tray;true},459=>{n.signal=!n.signal;true},470=>{n.system=!n.system;true},471=>{n.quick_reply=!n.quick_reply;true},472=>{n.diagnostic=!n.diagnostic;true},
            1..=3=>chat.is_some_and(|id|n.set_mode(id,(action-1)as u8)),4=>chat.is_some_and(|id|n.toggle(id)),_=>false
        }};if changed{if action==472{self.notice_stats_clear();}self.notice_commit_prefs(old);}
    }
    unsafe fn notice_duration_menu(&self){
        let Some(profile)=self.notice_pref_profile()else{return};
        let current=self.resume.borrow().notices.popup_time;
        let rows=notice_data::PopupTime::OPTIONS.into_iter().enumerate().map(|(i,secs)|{
            let time=notice_data::PopupTime::from_seconds(secs).unwrap();
            (i+1,format!("{} {}",if time==current{"✓"}else{" "},time.display()))
        }).collect::<Vec<_>>();
        let g=self.geo.get();self.busy.set(true);let choice=popup::show(self.hwnd,&rows,g.s(g.side+20),g.s(HEAD+60));self.busy.set(self.locked.get());
        if self.notice_pref_profile().as_ref()!=Some(&profile){return}
        let Some(secs)=choice.checked_sub(1).and_then(|i|notice_data::PopupTime::OPTIONS.get(i)).copied()else{return};
        let old=self.resume.borrow().notices.clone();
        let time=notice_data::PopupTime::from_seconds(secs).unwrap();if time==old.popup_time{return}
        self.resume.borrow_mut().notices.popup_time=time;self.notice_commit_prefs(old);
    }
    /// Opening the client dismisses existing popups, without marking any
    /// unseen conversation read or clearing its Windows history.
    pub(crate) unsafe fn notice_client_opened(&self){
        self.banner.shown.borrow_mut().clear();self.banner.test_popup.set(None);
        self.background_popup_clear();
        self.notice_destroy_windows();
        self.notice_timer();
    }
    unsafe fn notice_quiet_menu(&self){
        let Some(profile)=self.notice_pref_profile()else{return};
        if self.busy.replace(true){return}
        let old=self.resume.borrow().notices.clone();
        let choice=self.notice_quiet_dialog(&profile,old.quiet);
        self.busy.set(self.locked.get());
        let Some(quiet)=choice else{return};
        if self.notice_pref_profile().as_ref()!=Some(&profile)||self.resume.borrow().notices!=old||quiet==old.quiet{return}
        self.resume.borrow_mut().notices.quiet=quiet;
        self.notice_commit_prefs(old);
    }
    unsafe fn notice_selected_menu(&self){
        let Some(profile)=self.notice_pref_profile()else{return};
        let old=self.resume.borrow().notices.clone();
        if self.model.borrow().stream||old.stream{
            self.alert("Чтобы выбрать чаты, отключи режим стрима. Сейчас имена скрыты.");
            return
        }
        if self.busy.replace(true){return}
        let choice=self.notice_chats_dialog(&profile,&old);
        self.busy.set(self.locked.get());
        let Some(prefs)=choice else{return};
        if self.notice_pref_profile().as_ref()!=Some(&profile)||self.model.borrow().stream||self.resume.borrow().notices!=old||prefs==old{return}
        self.resume.borrow_mut().notices=prefs;
        self.notice_commit_prefs(old);
    }
    pub unsafe fn notice_menu(&self,chat:i64,x:i32,y:i32){let Some(profile)=self.notice_pref_profile()else{return};if chat==0||crate::secret_data::is_secret(chat){return}let prefs=self.resume.borrow().notices.clone();let mode=prefs.mode(chat);let mut items=["Обычные","Тихие · только в окне","Отключены"].iter().enumerate().map(|(i,name)|(i+1,format!("{}{}",if i==mode as usize{"✓ "}else{""},name))).collect::<Vec<_>>();items.push((0,String::new()));items.push((4,if prefs.chosen(chat){"✓ Выбран · убрать из списка".into()}else{"Добавить в выбранные чаты".into()}));let g=self.geo.get();self.busy.set(true);let n=popup::show(self.hwnd,&items,g.s(x),g.s(y));self.busy.set(self.locked.get());if self.notice_pref_profile().as_ref()==Some(&profile){self.notice_pref(n,Some(chat));}}
    unsafe fn notice_destroy_windows(&self){let olds=self.banner.windows.replace(vec![]);for Window{hwnd,data:_data,..} in olds{if IsWindow(hwnd)!=0{DestroyWindow(hwnd);}}}
    pub unsafe fn hide_notice(&self){self.center_before_hide();self.interrupt_quick_reply();self.notice_sound_stop();self.notice_system_clear();KillTimer(self.hwnd,TIMER);self.banner.pending.borrow_mut().clear();self.banner.shown.borrow_mut().clear();self.banner.tray_rows.borrow_mut().clear();self.banner.tray_clear_before.set(None);self.banner.tray_cleared.borrow_mut().clear();self.banner.requests.borrow_mut().clear();self.banner.route.replace(None);self.notice_destroy_windows();self.tray_refresh(false);}
    /// OS session lock is independent of the optional local PIN. Never leave
    /// preview windows or a notification activation pending while Windows is locked.
    pub unsafe fn notice_session_lock(&self,locked:bool){self.banner.session_locked.set(locked);self.hide_notice();self.sync_notices();self.tray_refresh(true);}
    pub unsafe fn notice_disconnect(&self){self.background_stop();self.background.borrow_mut().loaded_profile=None;self.hide_notice();self.notice_stats_clear();self.banner.rules.replace(Default::default());self.banner.seen.borrow_mut().clear();self.banner.center.replace(Default::default());self.banner.center_loaded.set(false);self.banner.center_dirty.set(false);self.banner.center_snapshot.replace(None);self.banner.last_os_check.set(None);self.banner.tray.unread.set(None);self.banner.tray.notice_enabled.set(false);self.tray_sync();self.tray_refresh(true);}
    pub unsafe fn notice_hide_quiet(&self){let not_quiet=|e:&Entry|self.resume.borrow().notices.mode(e.target.chat)!=1;self.banner.pending.borrow_mut().retain(|e|not_quiet(e)||self.resume.borrow().notices.delivery(e.target.chat,e.silent,local_minute(),false).tray);self.banner.shown.borrow_mut().retain(not_quiet);self.notice_rebuild();}
    fn notice_visible_here(&self,target:Target)->bool{if self.panel.open()||self.contact_is_open()||self.reading_filter_active()||self.busy.get()||self.picker_open(){return false}let ui=self.ui.borrow();if target.message<=0||ui.zoom.is_some()||!ui.forward.is_empty()||ui.history.pending()||!ui.hits.iter().any(|h|h.id==target.message){return false}drop(ui);let m=self.model.borrow();if !self.active.get()||m.current_id()!=Some(target.chat)||self.scroll.get()!=0||unsafe{IsWindowVisible(self.hwnd)==0||IsIconic(self.hwnd)!=0}{return false}let Some(c)=m.selected()else{return false};if c.loading||c.retry.is_some()||c.newer||c.anchor.get().is_some(){return false}match target.topic{Topic::Main=>c.forum.active==0&&c.forum.scope.is_none(),Topic::Forum(t)=>c.forum.active==t,Topic::Thread(t)=>c.forum.scope.as_ref().is_some_and(|s|!s.saved&&s.id==t),Topic::Saved(t)=>c.forum.scope.as_ref().is_some_and(|s|s.saved&&s.id==t)}}
    fn notice_delivery(&self,e:&Entry)->notice_data::LocalDelivery{let foreground=self.active.get()&&unsafe{IsWindowVisible(self.hwnd)!=0&&IsIconic(self.hwnd)==0};let mut local=self.resume.borrow().notices.delivery(e.target.chat,e.silent,local_minute(),foreground);if !e.popup{local.popup=None;}if self.banner.tray_cleared.borrow().contains(&(e.group,e.id)){local.tray=false;}local}
    fn notice_mode(&self,e:&Entry)->Option<bool>{self.notice_delivery(e).popup}
    pub(crate) fn notice_group_count(&self)->Option<notice_data::GroupCount>{if !self.notice_allowed()||!self.resume.try_borrow().is_ok_and(|r|r.notices.grouped_tray){return None}let rows=self.banner.tray_rows.try_borrow().ok()?;Some(notice_data::grouped_counts(rows.iter().map(|e|e.target)))}
    pub(crate) unsafe fn clear_notice_indicator(&self){if self.notice_group_count().is_none(){return}let mut rows=self.banner.tray_rows.borrow_mut();{let mut cleared=self.banner.tray_cleared.borrow_mut();cleared.extend(rows.iter().map(|e|(e.group,e.id)));while cleared.len()>TRAY_QUEUE*2{if let Some(id)=cleared.iter().next().copied(){cleared.remove(&id);}else{break}}}rows.clear();drop(rows);self.banner.tray_clear_before.set(Some(Instant::now()));self.tray_refresh(true);}
    fn notice_entry(&self,v:&Value,chat:i64,settings_chat:i64,group:i64,now:Instant,allow_popup:bool,sound_id:i64)->Option<Entry>{
        if group<=0||v["id"].as_i64().is_none_or(|n|n<=0){return None}
        let raw=&v["type"]["message"];
        let call=i32::try_from(number(&v["type"]["call_id"])).ok().filter(|id|*id>0).unwrap_or_default();
        let missed=raw["content"]["@type"]=="messageCall"&&raw["content"]["discard_reason"]["@type"]=="callDiscardReasonMissed";
        let target=match v["type"]["@type"].as_str(){
            Some("notificationTypeNewMessage")=>Target::event_identity(raw,chat)?,
            Some("notificationTypeNewSecretChat") if crate::secret_data::is_secret(chat)=>Target{chat,message:-number(&v["id"]),topic:Topic::Main},
            Some("notificationTypeNewCall") if call>0&&chat!=0=>Target{chat,message:-i64::from(call),topic:Topic::Main},
            Some("notificationTypeNewPushMessage") if chat!=0&&v["type"]["is_outgoing"]==false&&number(&v["type"]["message_id"])>0=>Target{chat,message:number(&v["type"]["message_id"]),topic:Topic::Main},
            _=>return None,
        };
        let generic=Target::from_message(raw,chat).is_none();let silent=v["is_silent"]==true;
        let foreground=self.active.get()&&unsafe{IsWindowVisible(self.hwnd)!=0&&IsIconic(self.hwnd)==0};let prefs=&self.resume.borrow().notices;let local=prefs.delivery(chat,silent,local_minute(),foreground);let popup=allow_popup&&local.popup.is_some();
        if !popup&&!local.tray{return None}
        // An event received during quiet hours, grouped-only mode or a silent
        // background event never becomes a popup when the clock/focus changes
        // during metadata verification. For indicator-only events keep only IDs.
        if !popup{return Some(Entry{group,id:number(&v["id"]),target,settings_chat,server_preview:false,sensitive:generic,silent,popup:false,generic,sound_id:0,native:false,call,missed,sender:0,sender_chat:false,body:String::new(),at:now})}
        if generic||!self.banner.rules.borrow().access(chat){return Some(Entry{group,id:number(&v["id"]),target,settings_chat,server_preview:false,sensitive:generic,silent,popup,generic:true,sound_id,native:false,call,missed,sender:0,sender_chat:false,body:String::new(),at:now})}
        let msg=dialogs::message(raw)?;let sensitive=crate::rich::preview_sensitive(&msg);let can_preview=v["type"]["show_preview"]==true&&prefs.content&&!sensitive;
        Some(Entry{group,id:number(&v["id"]),target,settings_chat,server_preview:can_preview,sensitive,silent,popup,generic:false,sound_id,native:false,call,missed,sender:msg.sender,sender_chat:msg.sender_is_chat,body:if can_preview{notice_data::safe_text(&crate::rich::preview_message(&msg),160)}else{String::new()},at:now})
    }
    unsafe fn notice_remove(&self,mut removed:impl FnMut(&Entry)->bool){{let mut center=self.banner.center.borrow_mut();let before=center.rows.len();center.rows.retain(|_,r|!removed(&Self::center_entry(r)));if center.rows.len()!=before{self.banner.center_dirty.set(true);}}self.notice_center_save();self.banner.pending.borrow_mut().retain(|e|!removed(e));self.banner.shown.borrow_mut().retain(|e|!removed(e));self.banner.tray_rows.borrow_mut().retain(|e|!removed(e));self.banner.native_rows.borrow_mut().retain(|row|{if removed(&row.entry){crate::toast_native::remove(&row.token);false}else{true}});self.tray_refresh(false);}
    pub(crate) unsafe fn notice_forget_call(&self,call:i32){self.notice_remove(|e|e.call==call);self.notice_rebuild();}
    pub(crate) fn notice_ring_allowed(&self,call:i32)->bool{
        if !self.notice_allowed()||!self.resume.borrow().notices.signal{return false}
        let mut shell=0;if unsafe{windows_sys::Win32::UI::Shell::SHQueryUserNotificationState(&mut shell)}<0||shell!=windows_sys::Win32::UI::Shell::QUNS_ACCEPTS_NOTIFICATIONS{return false}
        let now=Instant::now();let eligible=|e:&Entry|e.call==call&&e.sound_id==-1&&!e.silent&&self.resume.borrow().notices.signal_for(e.target.chat,e.silent,local_minute(),self.active.get())&&matches!(self.banner.rules.borrow().decision(e.target,e.settings_chat,false,now),Decision::Allow{..});
        self.banner.shown.borrow().iter().any(eligible)||self.banner.native_rows.borrow().iter().any(|r|eligible(&r.entry))
    }
    pub(crate) unsafe fn notice_forget_chat(&self,chat:i64){self.notice_remove(|e|e.target.chat==chat);self.notice_rebuild();}
    pub unsafe fn notify(&self,v:&Value){let chat=number(&v["chat_id"]);let group=number(&v["notification_group_id"]);let ids=v["removed_notification_ids"].as_array();if let Some(active)=self.banner.center_snapshot.borrow_mut().as_mut(){active.retain(|(g,id),_|*g!=group||!(v["total_count"]==0||ids.is_some_and(|xs|xs.iter().any(|x|number(x)==*id))));for item in v["added_notifications"].as_array().into_iter().flatten(){let id=number(&item["id"]);if item["type"]["@type"]=="notificationTypeNewMessage"&&id>0&&group>0{if let Some(t)=Target::event_identity(&item["type"]["message"],chat){active.insert((group,id),t);}}}while active.len()>4096{if let Some(key)=active.keys().next().copied(){active.remove(&key);}}}self.banner.tray_cleared.borrow_mut().retain(|(g,id)|*g!=group||!(v["total_count"]==0||ids.is_some_and(|xs|xs.iter().any(|x|number(x)==*id))));self.notice_remove(|e|e.group==group&&(v["total_count"]==0||ids.is_some_and(|ids|ids.iter().any(|id|number(id)==e.id))));
        if !self.notice_allowed(){self.hide_notice();return}let settings_chat=number(&v["notification_settings_chat_id"]);if settings_chat==0{self.notice_rebuild();return}
        let now=Instant::now();let sound_id=number(&v["notification_sound_id"]);let pending_limit=if self.resume.borrow().notices.grouped_tray{TRAY_PENDING}else{QUEUE};let mut queue=self.banner.pending.borrow_mut();for item in v["added_notifications"].as_array().into_iter().flatten().rev().take(pending_limit).collect::<Vec<_>>().into_iter().rev(){
            // ActiveNotifications is the startup replay; additions delivered
            // after it are authoritative and are not compared to a PC clock.
            if number(&item["date"])<=0{continue}
            let key=(group,number(&item["id"]));if key.1<=0||self.banner.seen.borrow().contains(&key){continue}
            {let mut seen=self.banner.seen.borrow_mut();seen.push_back(key);while seen.len()>2048{seen.pop_front();}}
            self.notice_stat("received");if let Some(e)=self.notice_entry(item,chat,settings_chat,group,now,true,sound_id){let delivery=self.notice_delivery(&e);if self.notice_visible_here(e.target){self.notice_stat("visible");continue}if delivery.popup.is_none()&&!delivery.tray{self.notice_stat("local");continue}if !queue.iter().any(|x|x.group==e.group&&x.id==e.id)&&!self.banner.shown.borrow().iter().any(|x|x.group==e.group&&x.id==e.id)&&!self.banner.tray_rows.borrow().iter().any(|x|x.group==e.group&&x.id==e.id){queue.push(e);}}else{self.notice_stat("local");}
        }if queue.len()>pending_limit{let drop=queue.len()-pending_limit;queue.drain(..drop);}drop(queue);self.notice_tick();
    }
    pub unsafe fn notice_metadata(&self,v:&Value){
        if let Some(count)=notice_data::tray_count(v){self.banner.tray.unread.set(Some(count));self.tray_refresh(false);}
        self.banner.rules.borrow_mut().event(v,Instant::now());let ty=v["@type"].as_str().unwrap_or_default();
        match ty{
            "updateChatReadInbox"=>{let chat=number(&v["chat_id"]);let seen=number(&v["last_read_inbox_message_id"]);if seen>0{self.notice_remove(|e|e.target.chat==chat&&e.target.topic==Topic::Main&&e.target.message>0&&e.target.message<=seen);}},
            "updateForumTopic"=>{let chat=number(&v["chat_id"]);let topic=number(&v["forum_topic_id"]);let seen=number(&v["last_read_inbox_message_id"]);if seen>0{self.notice_remove(|e|e.target.chat==chat&&matches!(e.target.topic,Topic::Forum(t) if i64::from(t)==topic)&&e.target.message>0&&e.target.message<=seen);}},
            "updateDeleteMessages"=>{let chat=number(&v["chat_id"]);let ids=v["message_ids"].as_array();let lost=|t:Target|t.chat==chat&&ids.is_some_and(|ids|ids.iter().any(|id|number(id)==t.message));self.notice_remove(|e|lost(e.target));if self.banner.route.borrow().as_ref().is_some_and(|r|lost(r.target)){self.banner.route.replace(None);}},
            "updateMessageContent"|"updateMessageEdited"=>{let chat=number(&v["chat_id"]);let id=number(&v["message_id"]);self.notice_remove(|e|e.target.chat==chat&&e.target.message==id);},
            "updateNotification"=>{let group=number(&v["notification_group_id"]);let id=number(&v["notification"]["id"]);let old=self.banner.shown.borrow().iter().chain(self.banner.pending.borrow().iter()).chain(self.banner.tray_rows.borrow().iter()).chain(self.banner.native_rows.borrow().iter().map(|r|&r.entry)).find(|e|e.group==group&&e.id==id).cloned();if let Some(old)=old{self.notice_remove(|e|e.group==group&&e.id==id);if let Some(mut e)=self.notice_entry(&v["notification"],old.target.chat,old.settings_chat,group,old.at,false,0).filter(|e|e.target.chat==old.target.chat&&e.target.message==old.target.message){e.at=old.at;let delivery=self.notice_delivery(&e);if delivery.tray&&self.banner.tray_clear_before.get().is_none_or(|at|e.at>at)&&matches!(self.banner.rules.borrow().decision(e.target,e.settings_chat,e.server_preview,Instant::now()),Decision::Allow{..}){self.banner.tray_rows.borrow_mut().push(e.metadata());}if delivery.popup.is_some()&&e.at.elapsed()<pending_ttl(){self.banner.pending.borrow_mut().push(e);}}}},
            "updateActiveNotifications"=>{if let Some(active)=notice_data::snapshot_ids(v){self.banner.center_snapshot.replace(Some(active));self.banner.center_until.set(Some(Instant::now()+Duration::from_secs(60)));}if let Some(groups)=v["groups"].as_array(){
                {let mut seen=self.banner.seen.borrow_mut();for g in groups{let group=number(&g["id"]);for n in g["notifications"].as_array().into_iter().flatten(){let key=(group,number(&n["id"]));if key.0>0&&key.1>0&&!seen.contains(&key){seen.push_back(key);while seen.len()>2048{seen.pop_front();}}}}}
                self.notice_remove(|e|!groups.iter().any(|g|number(&g["id"])==e.group&&number(&g["chat_id"])==e.target.chat&&g["notifications"].as_array().is_some_and(|xs|xs.iter().any(|n|number(&n["id"])==e.id))));}},_=>{}
        }
        if matches!(ty,"updateChatNotificationSettings"|"updateScopeNotificationSettings"|"updateChatHasProtectedContent"|"updateChatMessageAutoDeleteTime"|"updateSupergroup"|"updateBasicGroup"|"updateForumTopic"|"updateMessageContent"|"updateMessageEdited"|"updateDeleteMessages"|"updateNotification"|"updateActiveNotifications")&&(!self.banner.shown.borrow().is_empty()||!self.banner.tray_rows.borrow().is_empty()||!self.banner.pending.borrow().is_empty()||!self.banner.native_rows.borrow().is_empty()||self.banner.center.borrow().rows.values().any(|r|r.restore)){self.notice_tick();}else if !self.banner.windows.borrow().is_empty()&&self.banner.shown.borrow().is_empty(){self.notice_rebuild();}
    }
    unsafe fn notice_requests(&self,e:&Entry,now:Instant){let reqs=self.banner.rules.borrow().requests(e.target,e.settings_chat);let mut sent=self.banner.requests.borrow_mut();sent.retain(|_,at|now.saturating_duration_since(*at)<Duration::from_secs(8));for req in reqs{let key=req.to_string();if sent.len()<32&&!sent.contains_key(&key)&&self.send(req){sent.insert(key,now);}}}
    pub unsafe fn notice_tick(&self){
        if !self.notice_allowed(){self.hide_notice();return}
        let now=Instant::now();let entries=self.banner.pending.replace(vec![]);let mut waiting=vec![];let mut accepted=vec![];let mut group_rows=vec![];
        for mut e in entries{let age=now.saturating_duration_since(e.at);if age>=Duration::from_secs(600){self.notice_stat("expired");continue}if age>=pending_ttl(){config::wipe(&mut e.body);e.body.clear();e.sender=0;e.server_preview=false;e.generic=true;e.sound_id=0;e.silent=true;}let local=self.notice_delivery(&e);if local.popup.is_none()&&!local.tray{self.notice_stat("local");continue}if self.notice_visible_here(e.target){self.notice_stat("visible");continue}let decision=self.banner.rules.borrow().decision(e.target,e.settings_chat,e.server_preview,now);match decision{Decision::Deny=>{self.notice_stat("denied");},Decision::Pending=>{self.notice_requests(&e,now);waiting.push(e)},Decision::Allow{..}=>{self.notice_stat("admitted");if local.tray&&self.banner.tray_clear_before.get().is_none_or(|at|e.at>at){group_rows.push(e.metadata());}if local.popup.is_some(){accepted.push(e)}}}}
        // Sound is independent from banner placement and is never replayed
        // from an active snapshot. Zero is authoritative "no sound".
        for e in &mut accepted{self.notice_system_show(e);}
        let sound=accepted.iter().rev().find(|e|e.sound_id!=0&&e.popup&&self.notice_mode(e)==Some(false)&&self.resume.borrow().notices.signal_for(e.target.chat,e.silent,local_minute(),self.active.get())).cloned();
        self.banner.pending.replace(waiting);let mut shown=self.banner.shown.borrow_mut();for e in shown.iter_mut(){if !self.banner.rules.borrow().access(e.target.chat){e.body.clear();e.sender=0;e.server_preview=false;e.generic=true;}}
        let popup_time=self.resume.borrow().notices.popup_time;shown.retain(|e|popup_time.alive(now.saturating_duration_since(e.at))&&self.notice_mode(e).is_some()&&!self.notice_visible_here(e.target)&&matches!(self.banner.rules.borrow().decision(e.target,e.settings_chat,e.server_preview,now),Decision::Allow{..}));shown.extend(accepted.into_iter().map(|mut e|{e.at=now;e}));if shown.len()>QUEUE{let n=shown.len()-QUEUE;shown.drain(..n);}drop(shown);
        if let Some(e)=sound.filter(|_|self.banner.last_signal.get().is_none_or(|last|now.saturating_duration_since(last)>=Duration::from_secs(3))){self.notice_sound_start(&e);}
        self.notice_sound_tick();self.notice_system_tick();self.center_restore();self.notice_center_save();
        let expired=self.banner.quick_reply.borrow().as_ref().is_some_and(|q|q.until<=now);if expired{let q=self.banner.quick_reply.borrow_mut().take();if let Some(mut q)=q{self.quick_reply_cancel_text(&mut q,"Telegram не ответил вовремя.");}}
        // Only metadata of verified live events. Retain until Telegram removes
        // them, local dismissal or policy change. Never replay old groups.
        let mut grouped=self.banner.tray_rows.borrow_mut();grouped.retain(|e|self.notice_delivery(e).tray&&matches!(self.banner.rules.borrow().decision(e.target,e.settings_chat,false,now),Decision::Allow{..}));for e in group_rows{if !grouped.iter().any(|x|x.group==e.group&&x.id==e.id){grouped.push(e);}}if grouped.len()>TRAY_QUEUE{let n=grouped.len()-TRAY_QUEUE;grouped.drain(..n);}drop(grouped);self.tray_refresh(false);
        if self.banner.route.borrow().as_ref().is_some_and(|r|now.saturating_duration_since(r.at)>Duration::from_secs(15)){self.banner.route.replace(None);}
        self.notice_rebuild();self.notice_timer();
    }
    unsafe fn notice_timer(&self){
        let now=Instant::now();
        let fast=self.banner.route.borrow().is_some()||self.banner.sound_request.borrow().is_some()||self.banner.playing_sound.borrow().is_some()||self.banner.quick_reply.borrow().is_some();
        let pending=!self.banner.pending.borrow().is_empty()||self.banner.center.borrow().rows.values().any(|r|r.restore)&&(self.banner.center_snapshot.borrow().is_some()||self.banner.center_until.get().is_some_and(|t|t>now));
        let shown=self.banner.shown.borrow();
        // No 300ms refresh spin for a long-lived static popup. Poll shell
        // changes at most every 5s, but wake exactly at the nearest expiry.
        let mut next=if fast{Some(300u32)}else if pending{Some(1000)}else if !shown.is_empty()||!self.banner.native_rows.borrow().is_empty()||self.banner.test_popup.get().is_some(){Some(5000)}else{None};
        let time=self.resume.borrow().notices.popup_time;
        if let Some(at)=self.banner.test_popup.get(){if let Some(left)=time.remaining(now.saturating_duration_since(at)){if left.is_zero(){self.banner.test_popup.set(None);}else{let ms=left.as_millis().clamp(16,5000) as u32;next=Some(next.map_or(ms,|n|n.min(ms)));}}}
        for e in shown.iter(){if let Some(left)=time.remaining(now.saturating_duration_since(e.at)){let ms=left.as_millis().clamp(16,5000) as u32;next=Some(next.map_or(ms,|n|n.min(ms)));}}
        drop(shown);
        if let Some(ms)=next{SetTimer(self.hwnd,TIMER,ms,None);}else{KillTimer(self.hwnd,TIMER);}
    }
    pub(crate) unsafe fn notice_center_load(&self,p:&profiles::Profile,me:i64){
        if p.bot||me<=0{return}
        let value=profiles::notice_center(p,me,None).ok().and_then(|v|notice_data::CenterLedger::parse(&v,crate::date_ui::now()));
        let Some(mut ledger)=value else{self.banner.center_loaded.set(false);return};
        let before=ledger.clone();if !ledger.rows.is_empty(){let tags=crate::toast_native::history_tags();ledger.boot(tags.as_ref());}
        if let Some(active)=self.banner.center_snapshot.borrow().as_ref(){ledger.snapshot(active);}
        self.banner.center_dirty.set(before!=ledger);self.banner.center.replace(ledger);self.banner.center_loaded.set(true);self.banner.center_until.set(Some(Instant::now()+Duration::from_secs(60)));self.notice_center_save();
    }
    fn notice_center_save(&self)->bool{
        if !self.banner.center_loaded.get()||!self.banner.center_dirty.get(){return true}
        let Some(p)=self.profile()else{return false};let Ok(m)=self.model.try_borrow()else{return false};let me=m.me;drop(m);
        if me<=0{return false}
        let data=self.banner.center.borrow().packet();
        if profiles::notice_center(&p,me,Some(&data)).is_err(){return false}
        self.banner.center_dirty.set(false);true
    }
    fn center_entry(row:&notice_data::CenterMeta)->Entry{Entry{group:row.key.0,id:row.key.1,target:row.target,settings_chat:row.settings,server_preview:false,sensitive:false,silent:true,popup:false,generic:false,sound_id:0,native:true,call:0,missed:false,sender:0,sender_chat:false,body:String::new(),at:Instant::now()}}
    fn center_drop(&self,key:notice_data::NoticeKey){if self.banner.center.borrow_mut().rows.remove(&key).is_some(){self.banner.center_dirty.set(true);}}
    fn center_record(&self,e:&Entry,token:&str)->bool{
        if !self.banner.center_loaded.get()||e.sensitive||e.call>0||e.target.message<=0||crate::secret_data::is_secret(e.target.chat)||!self.banner.rules.borrow().access(e.target.chat)||matches!(e.target.topic,Topic::Saved(_)){return false}
        let epoch=crate::date_ui::now();if epoch<=0{return false}
        self.banner.center.borrow_mut().insert(notice_data::CenterMeta{key:(e.group,e.id),target:e.target,settings:e.settings_chat,at:epoch,token:token.to_owned(),restore:false,silent:e.silent});
        self.banner.center_dirty.set(true);self.notice_center_save()
    }
    unsafe fn center_before_hide(&self){
        if !self.banner.center_loaded.get()||self.banner.native_rows.borrow().is_empty(){return}
        let tags=crate::toast_native::history_tags();let now=Instant::now();
        let mut ledger=self.banner.center.borrow_mut();
        for row in self.banner.native_rows.borrow().iter(){
            let key=(row.entry.group,row.entry.id);
            if tags.as_ref().is_some_and(|tags|!tags.contains(&row.token[..16])){if ledger.rows.remove(&key).is_some(){self.banner.center_dirty.set(true);}}
            else if let Some(saved)=ledger.rows.get_mut(&key){if !saved.restore{saved.restore=true;self.banner.center_dirty.set(true);}}
        }
        drop(ledger);self.notice_center_save();self.banner.center_until.set(Some(now+Duration::from_secs(60)));
    }
    unsafe fn center_restore(&self){
        if !self.banner.center_loaded.get()||!self.notice_allowed()||!self.banner.native_registered.get(){return}
        let prefs=self.resume.borrow().notices.clone();let now=Instant::now();let epoch=crate::date_ui::now();
        if !prefs.enabled||!prefs.system{let mut l=self.banner.center.borrow_mut();if !l.rows.is_empty(){l.rows.clear();self.banner.center_dirty.set(true);}drop(l);self.notice_center_save();return}
        let Some(active)=self.banner.center_snapshot.borrow().clone()else{return};
        let before=self.banner.center.borrow().rows.len();self.banner.center.borrow_mut().snapshot(&active);if self.banner.center.borrow().rows.len()!=before{self.banner.center_dirty.set(true);}
        let rows=self.banner.center.borrow().rows.values().filter(|r|r.restore).cloned().collect::<Vec<_>>();let Some(profile)=self.profile()else{return};
        for row in rows{
            if epoch<row.at||epoch.saturating_sub(row.at)>=notice_data::CENTER_TTL||prefs.mode(row.target.chat)!=0||prefs.only_selected&&!prefs.chosen(row.target.chat)||self.notice_visible_here(row.target){self.center_drop(row.key);continue}
            let e=Self::center_entry(&row);
            let decision=self.banner.rules.borrow().decision(row.target,row.settings,false,now);
            match decision{Decision::Deny=>self.center_drop(row.key),Decision::Pending=>{if self.banner.center_until.get().is_none_or(|until|now>=until){self.center_drop(row.key);}else{self.notice_requests(&e,now);}},Decision::Allow{..}=>{
                if !self.banner.rules.borrow().access(row.target.chat){self.center_drop(row.key);continue}
                let token=row.token.clone();let mut stored=row.clone();stored.restore=false;
                self.banner.center.borrow_mut().insert(stored);self.banner.center_dirty.set(true);
                if !self.notice_center_save(){self.center_drop(row.key);continue}
                // Old unread card is center-only, generic, no popup/no sound.
                if crate::toast_native::show(&token,"Hadal","Непрочитанное уведомление Telegram",true,prefs.quick_reply&&!matches!(row.target.topic,Topic::Saved(_)))==crate::toast_native::ResultKind::Shown{
                    self.banner.native_rows.borrow_mut().push(NativeRow{token,profile:profile.id.clone(),entry:e,created:now,expires:now+Duration::from_secs((notice_data::CENTER_TTL-(epoch-row.at)).max(1)as u64),details:false});
                }else{self.center_drop(row.key);}
            }}
        }
        self.notice_center_save();
    }
    unsafe fn notice_system_clear(&self){self.banner.test_popup.set(None);if let Some(token)=self.banner.test_token.borrow_mut().take(){crate::toast_native::remove(&token);}let mut rows=self.banner.native_rows.borrow_mut();for row in rows.drain(..){crate::toast_native::remove(&row.token);}}
    pub(crate) fn notice_registered(&self)->bool{self.banner.native_registered.get()||{
        let ok=std::env::current_exe().ok().is_some_and(|p|crate::toast_shell::register(&p).is_ok());
        if ok{self.banner.native_registered.set(true);}ok
    }}
    unsafe fn notice_system_show(&self,e:&mut Entry){
        if !self.resume.borrow().notices.system||!self.banner.native_registered.get()||self.resume.borrow().notices.mode(e.target.chat)==1{return}
        let Some(profile)=self.profile()else{return};let Ok(token)=profiles::mcp_nonce()else{return};
        let now=Instant::now();let details=!e.generic&&!e.sensitive&&e.server_preview&&matches!(self.banner.rules.borrow().decision(e.target,e.settings_chat,true,now),Decision::Allow{preview:true});
        let (title,body)=if details{
            let m=self.model.borrow();let title=m.ids.get(&e.target.chat).and_then(|i|m.chats.get(*i)).map(|c|notice_data::safe_text(&c.name,90)).unwrap_or_else(||"Telegram".into());(title,if e.body.is_empty(){"Новое сообщение".into()}else{e.body.clone()})
        }else{("Hadal".into(),if e.call>0{"Входящий звонок Telegram".into()}else if e.missed{"Пропущенный звонок Telegram".into()}else{"Новое сообщение Telegram".into()})};
        let mut state=0;let shell=windows_sys::Win32::UI::Shell::SHQueryUserNotificationState(&mut state)>=0&&state==windows_sys::Win32::UI::Shell::QUNS_ACCEPTS_NOTIFICATIONS;
        self.center_record(e,&token);
        match crate::toast_native::show(&token,&title,&body,true,self.resume.borrow().notices.quick_reply&&!e.generic&&!e.sensitive&&e.call==0&&e.target.message>0&&!matches!(e.target.topic,Topic::Saved(_))){
            crate::toast_native::ResultKind::Shown=>{
                self.notice_stat("os_shown");e.native=!shell||e.at.elapsed()>=pending_ttl();let mut rows=self.banner.native_rows.borrow_mut();
                while rows.len()>=128{let old=rows.remove(0);crate::toast_native::remove(&old.token);self.center_drop((old.entry.group,old.entry.id));}
                rows.push(NativeRow{token,profile:profile.id,entry:e.metadata(),created:now,expires:now+Duration::from_secs(2*60*60),details});
            },
            crate::toast_native::ResultKind::Disabled=>{self.center_drop((e.group,e.id));e.native=true;e.sound_id=0;},
            crate::toast_native::ResultKind::Unavailable=>{self.center_drop((e.group,e.id));self.notice_stat("os_failed");}
        }
    }
    unsafe fn notice_system_tick(&self){
        let now=Instant::now();let profile=self.profile().map(|p|p.id);
        let tags=if !self.banner.native_rows.borrow().is_empty()&&self.banner.last_os_check.get().is_none_or(|t|now.saturating_duration_since(t)>=Duration::from_secs(5)){self.banner.last_os_check.set(Some(now));crate::toast_native::history_tags()}else{None};
        let mut dismissed=std::collections::BTreeSet::new();
        self.banner.native_rows.borrow_mut().retain(|row|{
            let e=&row.entry;let user_dismissed=tags.as_ref().is_some_and(|tags|now.saturating_duration_since(row.created)>=Duration::from_secs(3)&&!tags.contains(&row.token[..16]));
            let prefs=&self.resume.borrow().notices;
            let keep=!user_dismissed&&profile.as_ref()==Some(&row.profile)&&now<row.expires&&self.notice_allowed()&&!self.notice_visible_here(e.target)&&prefs.system&&prefs.enabled&&prefs.mode(e.target.chat)==0&&(!prefs.only_selected||prefs.chosen(e.target.chat))&&matches!(self.banner.rules.borrow().decision(e.target,e.settings_chat,row.details,now),Decision::Allow{preview} if !row.details||preview&&prefs.content);
            if !keep{let key=(e.group,e.id);self.center_drop(key);if user_dismissed{dismissed.insert(key);}crate::toast_native::remove(&row.token);}keep
        });
        if !dismissed.is_empty(){self.banner.shown.borrow_mut().retain(|e|!dismissed.contains(&(e.group,e.id)));self.banner.pending.borrow_mut().retain(|e|!dismissed.contains(&(e.group,e.id)));}
        self.notice_center_save();
    }
    pub(crate) unsafe fn reply_system_notice(&self,token:&str)->bool{
        if !self.notice_allowed()||!self.resume.borrow().notices.quick_reply||self.busy.get()||self.banner.quick_reply.borrow().is_some(){return false}
        let row={let mut rows=self.banner.native_rows.borrow_mut();let Some(i)=rows.iter().position(|row|row.token==token)else{return false};rows.remove(i)};
        crate::toast_native::remove(&row.token);self.center_drop((row.entry.group,row.entry.id));self.notice_center_save();
        if self.profile().is_none_or(|p|p.id!=row.profile)||Instant::now()>=row.expires||row.entry.generic||row.entry.sensitive||row.entry.call>0||row.entry.target.message<=0||matches!(row.entry.target.topic,Topic::Saved(_))||!self.banner.rules.borrow().access(row.entry.target.chat){return false}
        let token=self.banner.next();let target=row.entry.target;let reply=QuickReply{token,profile:row.profile,me:self.model.borrow().me,target,phase:0,until:Instant::now()+Duration::from_secs(30),text:None,title:String::new(),chat_kind:String::new(),allowed:false};
        self.banner.quick_reply.replace(Some(reply));SetTimer(self.hwnd,TIMER,300,None);self.quick_reply_request(0,json!({"@type":"getMessage","chat_id":target.chat,"message_id":target.message}));true
    }
    unsafe fn quick_reply_request(&self,phase:u8,mut request:Value){
        let token={let mut slot=self.banner.quick_reply.borrow_mut();let Some(q)=slot.as_mut()else{return};q.phase=phase;q.until=Instant::now()+Duration::from_secs(30);q.token};
        request["@extra"]=json!({"op":"notice_quick_reply","token":token,"phase":phase});
        if !self.send(request){let q=self.banner.quick_reply.borrow_mut().take();if let Some(mut q)=q{self.quick_reply_cancel_text(&mut q,"Очередь Telegram недоступна.");}}
    }
    fn quick_reply_valid(&self,q:&QuickReply)->bool{
        self.notice_allowed()&&self.resume.borrow().notices.quick_reply&&!self.locked.get()&&q.me==self.model.borrow().me&&self.profile().is_some_and(|p|p.id==q.profile)&&self.banner.rules.borrow().access(q.target.chat)&&!self.resume.borrow().load_failed&&Instant::now()<q.until
    }
    pub(crate) unsafe fn notice_quick_reply_event(&self,v:&Value)->bool{
        let ex=&v["@extra"];if ex["op"]!="notice_quick_reply"{return false}
        let Some(mut q)=self.banner.quick_reply.borrow_mut().take()else{return true};
        if ex["token"].as_u64()!=Some(q.token)||ex["phase"].as_u64()!=Some(u64::from(q.phase)){self.banner.quick_reply.replace(Some(q));return true}
        if !self.quick_reply_valid(&q) {
            self.park_quick_reply(&q);
            return true;
        }
        let t=q.target;let ty=v["@type"].as_str().unwrap_or("");
        let next=match q.phase{
            0 if ty=="message"&&t.matches(v)=>Some((1,json!({"@type":"getMessageProperties","chat_id":t.chat,"message_id":t.message}))),
            1 if ty=="messageProperties"&&v["can_be_replied"]==true=>Some((2,json!({"@type":"getChat","chat_id":t.chat}))),
            2 if ty=="chat"&&number(&v["id"])==t.chat&&v["block_list"].is_null()&&v["has_protected_content"]==false&&number(&v["message_auto_delete_time"])==0=>{
                q.title=notice_data::safe_text(v["title"].as_str().unwrap_or("Чат Telegram"),120);
                q.chat_kind=if v["type"]["@type"]=="chatTypeSupergroup"&&v["type"]["is_channel"]==true{"channel".into()}else{v["type"]["@type"].as_str().unwrap_or("").into()};
                q.allowed=v["permissions"]["can_send_basic_messages"]==true;
                if q.chat_kind=="chatTypePrivate"&&q.allowed{Some((4,Value::Null))}
                else if matches!(q.chat_kind.as_str(),"channel"|"chatTypeSupergroup"|"chatTypeBasicGroup"){
                    let me=self.model.borrow().me;
                    Some((3,json!({"@type":"getChatMember","chat_id":t.chat,"member_id":{"@type":"messageSenderUser","user_id":me}})))
                }else{None}
            },
            3 if ty=="chatMember"&&crate::group_data::sender(&v["member_id"])==Some((false,self.model.borrow().me))=>{
                let status=&v["status"];let allow=if q.chat_kind=="channel"{crate::group_data::status_allows(status,"can_post_messages")}else{match status["@type"].as_str(){Some("chatMemberStatusCreator")=>status["is_member"]==true,Some("chatMemberStatusAdministrator")=>true,Some("chatMemberStatusMember")=>q.allowed,Some("chatMemberStatusRestricted")=>status["is_member"]==true&&status["permissions"]["can_send_basic_messages"]==true,_=>false}};
                if allow{Some((4,Value::Null))}else{None}
            },
            4 if matches!(t.topic,Topic::Forum(topic) if ty=="forumTopic"&&number(&v["info"]["chat_id"])==t.chat&&number(&v["info"]["forum_topic_id"])==i64::from(topic)&&v["info"]["is_closed"]!=true&&v["info"]["is_hidden"]!=true)=>Some((5,Value::Null)),
            4 if matches!(t.topic,Topic::Thread(thread) if ty=="messageThreadInfo"&&number(&v["chat_id"])==t.chat&&number(&v["message_thread_id"])==thread)=>Some((5,Value::Null)),
            _=>None,
        };
        let Some((phase,request))=next else{self.quick_reply_cancel_text(&mut q,"Telegram не подтвердил точный адрес или возможность ответа.");return true};
        if phase==4&&request.is_null(){
            let topic=match t.topic{Topic::Main=>None,Topic::Forum(id)=>Some(json!({"@type":"getForumTopic","chat_id":t.chat,"forum_topic_id":id})),Topic::Thread(_)=>Some(json!({"@type":"getMessageThread","chat_id":t.chat,"message_id":t.message})),Topic::Saved(_)=>return true};
            if let Some(req)=topic{self.banner.quick_reply.replace(Some(q));self.quick_reply_request(4,req);return true}
        }else if phase!=5{self.banner.quick_reply.replace(Some(q));self.quick_reply_request(phase,request);return true}
        // All rights and exact topic verified. The dialog does not navigate
        // nor emit viewMessages; the existing draft and active chat are untouched.
        if q.text.is_none(){
            if self.busy.get(){return true}
            let title=format!("Ответить: {}",q.title);
            self.busy.set(true);let body=modal::prompt(self.hwnd,&title,"Ответ на конкретное входящее сообщение. Текст будет отправлен только после подтверждения.",false,self.text_limits().text);self.busy.set(self.locked.get());
            let Some(mut body)=body.filter(|s|!s.trim().is_empty())else{return true};
            if self.locked.get()||self.profile().is_none_or(|p|p.id!=q.profile)||!self.approve("Отправить быстрый ответ?",&format!("Получатель: {}\n\n{}",q.title,body),"Отправить"){config::wipe(&mut body);return true}
            q.text=Some(body);q.token=self.banner.next();q.until=Instant::now()+Duration::from_secs(30);self.banner.quick_reply.replace(Some(q));
            let _=self.checkpoint_later();
            self.quick_reply_request(0,json!({"@type":"getMessage","chat_id":t.chat,"message_id":t.message}));return true
        }
        let topic=match t.topic{Topic::Main=>Value::Null,Topic::Forum(id)=>json!({"@type":"messageTopicForum","forum_topic_id":id}),Topic::Thread(id)=>json!({"@type":"messageTopicThread","message_thread_id":id}),Topic::Saved(_)=>return true};
        if !self.quick_reply_valid(&q){self.quick_reply_cancel_text(&mut q,"Адрес или доступ изменился.");return true}
        let body=q.text.as_ref().unwrap();
        if body.encode_utf16().count()>self.text_limits().text{self.quick_reply_cancel_text(&mut q,"Текст превышает лимит Telegram.");return true}
        let allocated=self.book.borrow_mut().allocate(t.chat,None,body);let seq=match allocated{Ok(seq)=>seq,Err(_)=>{self.quick_reply_cancel_text(&mut q,"Очередь сообщений переполнена.");return true}};
        let mut req=network::text_request(t.chat,body,seq);req["topic_id"]=topic.clone();req["reply_to"]=crate::actions::reply(t.message);
        self.book.borrow_mut().reply(seq,t.message);let display=if let Topic::Forum(id)=t.topic{id}else{0};
        self.book.borrow_mut().destination(seq,t.chat,display,&topic);
        if !self.send(req){self.book.borrow_mut().cancel(seq);self.quick_reply_cancel_text(&mut q,"Telegram не принял запрос.");}
        else { let _=self.checkpoint_later(); }
        true
    }
    unsafe fn quick_reply_cancel_text(&self,q:&mut QuickReply,why:&str) {
        let Some(body)=q.text.as_deref() else {
            if !self.locked.get() && !self.busy.get() { self.alert(why); }
            return;
        };
        let mut prompt = format!("{why}\nСкопировать текст? При отмене он останется в очереди восстановления, если доступ к чату сохранён.");
        while self.quick_reply_storage_allowed(q) && !self.locked.get()
            && !self.banner.session_locked.get() && !self.busy.get() && !self.model.borrow().stream
        {
            if !self.approve("Ответ не отправлен",&prompt,"Скопировать") { break; }
            if !self.quick_reply_storage_allowed(q) || self.banner.session_locked.get()
                || self.locked.get() || self.model.borrow().stream { break; }
            if file_ui::clipboard(self.hwnd,body).is_ok() {
                let _ = self.checkpoint_later();
                return;
            }
            prompt = "Буфер обмена недоступен. Повторить копирование? При отмене текст останется в очереди восстановления.".into();
        }
        self.park_quick_reply(q);
    }

    fn quick_reply_storage_allowed(&self, q: &QuickReply) -> bool {
        q.text.is_some() && self.profile().is_some_and(|p| p.id == q.profile && !p.bot)
            && self.model.borrow().me == q.me && q.me > 0
            && self.resume.borrow().loaded && !self.resume.borrow().load_failed
            && !crate::secret_data::is_secret(q.target.chat)
            && self.banner.rules.borrow().access(q.target.chat)
            && !self.resume.borrow().dev_archive.policy.access_revoked(q.target.chat)
    }

    unsafe fn park_quick_reply(&self, q: &QuickReply) {
        if !self.quick_reply_storage_allowed(q) { return; }
        let Some(v) = q.recovery() else { return };
        let mut r = self.resume.borrow_mut();
        r.recover.push(v);
        r.quick_unseen = true;
        drop(r);
        self.redraw();
        // Wait until the current notification/lock handler has released its borrows.
        SetTimer(self.hwnd, crate::timer_ids::QUICK_SAVE, 100, None);
    }

    pub(crate) unsafe fn interrupt_quick_reply(&self) {
        let interrupted = self.banner.quick_reply.borrow_mut().take();
        if let Some(q) = interrupted { self.park_quick_reply(&q); }
    }

    pub(crate) fn quick_reply_snapshot(&self) -> Option<Value> {
        let slot = self.banner.quick_reply.borrow();
        let reply = slot.as_ref()?;
        if !self.quick_reply_storage_allowed(reply) { return None; }
        let mut row = reply.recovery()?;
        // A crash could fall between submitting to TDLib and the next disk write.
        row["failed"] = Value::Null;
        row["quick_unseen"] = Value::Null;
        Some(row)
    }
    pub(crate) unsafe fn open_system_notice(&self,token:&str)->bool{
        if self.background_open(token){return true}
        if crate::toast_shell::token(&format!("{}{token}",crate::toast_shell::URI_PREFIX)).is_none()||!self.notice_allowed(){return false}
        let test=self.banner.test_token.borrow().as_deref()==Some(token);if test{self.banner.test_popup.set(None);self.banner.test_token.borrow_mut().take();crate::toast_native::remove(token);self.tray_restore();return true}
        let row={let mut rows=self.banner.native_rows.borrow_mut();let Some(i)=rows.iter().position(|row|row.token==token)else{return false};rows.remove(i)};
        crate::toast_native::remove(&row.token);self.center_drop((row.entry.group,row.entry.id));self.notice_center_save();
        if self.profile().is_none_or(|p|p.id!=row.profile)||Instant::now()>=row.expires||!matches!(self.banner.rules.borrow().decision(row.entry.target,row.entry.settings_chat,false,Instant::now()),Decision::Allow{..}){return false}
        if row.entry.call>0{self.tray_restore();self.open_notified_call(row.entry.call);return true}
        if row.entry.generic||!self.banner.rules.borrow().access(row.entry.target.chat){self.tray_restore();return true}
        self.notice_open_target(row.entry.target);true
    }
    fn notice_sound_allowed(&self,group:i64,id:i64)->bool{
        if !self.notice_allowed(){return false}
        let mut state=0;let shell=unsafe{windows_sys::Win32::UI::Shell::SHQueryUserNotificationState(&mut state)}>=0&&state==windows_sys::Win32::UI::Shell::QUNS_ACCEPTS_NOTIFICATIONS;
        shell&&self.banner.shown.borrow().iter().any(|e|e.group==group&&e.id==id&&self.notice_mode(e)==Some(false)&&self.resume.borrow().notices.signal_for(e.target.chat,e.silent,local_minute(),self.active.get())&&matches!(self.banner.rules.borrow().decision(e.target,e.settings_chat,false,Instant::now()),Decision::Allow{..}))
    }
    unsafe fn notice_sound_stop(&self){
        self.banner.sound_request.borrow_mut().take();
        if self.banner.playing_sound.borrow_mut().take().is_some(){let _=PlaySoundW(null(),null_mut(),0);}
    }
    unsafe fn notice_sound_start(&self,e:&Entry){
        if !self.notice_sound_allowed(e.group,e.id){return}
        self.banner.last_signal.set(Some(Instant::now()));
        if e.sound_id==-1{let _=MessageBeep(MB_OK);return}
        if e.sound_id<=0||self.banner.sound_request.borrow().is_some()||self.banner.playing_sound.borrow().is_some(){return}
        let token=self.banner.next();let req=SoundRequest{token,group:e.group,id:e.id,sound:e.sound_id,file:0,until:Instant::now()+Duration::from_secs(7),job:None};
        if self.send(json!({"@type":"getSavedNotificationSound","notification_sound_id":e.sound_id.to_string(),"@extra":{"op":"notice_sound_meta","token":token}})){self.banner.sound_request.replace(Some(req));}
    }
    pub(crate) unsafe fn notice_sound_event(&self,v:&Value)->bool{
        let op=v["@extra"]["op"].as_str().unwrap_or("");
        let update=v["@type"]=="updateFile";let own=matches!(op,"notice_sound_meta"|"notice_sound_download");
        if !own&&!update{return false}
        let mut slot=self.banner.sound_request.borrow_mut();let Some(r)=slot.as_mut()else{return own};
        if own&&v["@extra"]["token"].as_u64()!=Some(r.token){return true}
        if !self.notice_sound_allowed(r.group,r.id)||r.until<Instant::now(){slot.take();return own}
        if own&&v["@type"]=="error"{slot.take();return true}
        let f=if op=="notice_sound_meta"{if v["@type"]!="notificationSound"||number(&v["id"])!=r.sound||!matches!(number(&v["duration"]),1..=10){slot.take();return true}crate::media::File::parse(&v["sound"])}
            else{crate::media::File::parse(if update{&v["file"]}else{v})};
        let Some(f)=f else{return own};
        if op=="notice_sound_meta"{r.file=f.id;}else if f.id!=r.file{return own}
        if f.size>2*1024*1024||f.downloaded>2*1024*1024||self.files.borrow().secret_excluded(f.id){slot.take();return own}
        if !f.path.is_empty()&&r.job.is_none(){
            if crate::file_tools::fingerprint(&f.path).is_some_and(|p|p.0>0&&p.0<=2*1024*1024){r.job=crate::tgs::codec::PlaybackJob::start(f.path,false,true).ok();}
            if r.job.is_none(){slot.take();}
        }else if op=="notice_sound_meta"&&!f.active{
            if !self.send(json!({"@type":"downloadFile","file_id":f.id,"priority":16,"offset":0,"limit":2097152,"synchronous":false,"@extra":{"op":"notice_sound_download","token":r.token}})){slot.take();}
        }return own
    }
    unsafe fn notice_sound_tick(&self){
        let now=Instant::now();
        if self.banner.playing_sound.borrow().as_ref().is_some_and(|p|p.until<=now||!self.notice_sound_allowed(p.group,p.id)){if self.banner.playing_sound.borrow_mut().take().is_some(){let _=PlaySoundW(null(),null_mut(),0);}}
        let mut slot=self.banner.sound_request.borrow_mut();let Some(r)=slot.as_ref()else{return};
        if r.until<=now||!self.notice_sound_allowed(r.group,r.id){slot.take();return}
        if let Some(result)=r.job.as_ref().and_then(|j|j.poll()){
            let group=r.group;let id=r.id;slot.take();
            if let Ok(temp)=result{let path:Vec<u16>=std::os::windows::ffi::OsStrExt::encode_wide(temp.0.as_os_str()).chain([0]).collect();if PlaySoundW(path.as_ptr(),null_mut(),0x00020000|0x0001|0x0002)!=0{self.banner.playing_sound.replace(Some(PlayingSound{_temp:temp,group,id,until:now+Duration::from_secs(10)}));}}
        }
    }
    fn notice_faces(&self)->Vec<Face>{
        let now=Instant::now();let m=self.model.borrow();let content=self.resume.borrow().notices.content;
        let shown=self.banner.shown.borrow();let eligible=shown.iter().filter(|e|!e.native).filter_map(|e|{let quiet=self.notice_mode(e)?;if let Decision::Allow{preview}=self.banner.rules.borrow().decision(e.target,e.settings_chat,e.server_preview,now){Some((e,quiet,preview))}else{None}}).collect::<Vec<_>>();
        let keys=eligible.iter().map(|(e,q,_)|(e.target,*q)).collect::<Vec<_>>();
        notice_data::stack(&keys,STACK).into_iter().map(|(index,count)|{let (e,quiet,preview)=eligible[index];let details=notice_data::details_allowed(content,e.server_preview,preview,e.sensitive);
            let (title,sender,body)=if details{let title=m.ids.get(&e.target.chat).and_then(|i|m.chats.get(*i)).map(|c|{let topic=if let Topic::Forum(t)=e.target.topic{c.forum.topics.iter().find(|x|x.id==t).map(|t|format!(" · {}",t.name)).unwrap_or_default()}else{String::new()};format!("{}{}",c.name,topic)}).unwrap_or_else(||"Чат Telegram".into());let sender=if e.sender_chat{m.ids.get(&e.sender).and_then(|i|m.chats.get(*i)).map(|c|c.name.as_str()).unwrap_or("")}else{m.users.get(&e.sender).map(String::as_str).unwrap_or("")};(notice_data::safe_text(&crate::preview_privacy::redact(e.target.chat,e.sender,&title,&title),90),if sender==title{"".into()}else{notice_data::safe_text(&crate::preview_privacy::redact(e.target.chat,e.sender,sender,sender),60)},if e.body.is_empty(){"Новое сообщение".into()}else{e.body.clone()})}else{(if e.call>0{"Входящий звонок".into()}else if e.missed{"Пропущенный звонок".into()}else if e.sensitive{"Служебное сообщение".into()}else{"Новое сообщение".into()},String::new(),"Открыть Hadal →".into())};let keys=eligible.iter().filter(|(other,q,_)|other.target.chat==e.target.chat&&other.target.topic==e.target.topic&&*q==quiet).map(|(other,_,_)|(other.group,other.id)).collect();Face{background:None,test:false,chat:e.target.chat,topic:e.target.topic,quiet,target:e.target,generic:e.generic||!self.banner.rules.borrow().access(e.target.chat),call:e.call,count,title,sender,body,details,keys}
        }).collect()
    }
    #[cfg(test)]pub(crate) fn notice_fixture_faces(&self)->Vec<(HWND,usize,Target,bool,usize)>{
        self.banner.windows.borrow().iter().map(|w|(w.hwnd,w.data.token,w.data.face.target,w.data.face.generic,w.data.face.count)).collect()
    }
    #[cfg(test)]pub(crate) fn notice_fixture_age(&self,age:Duration){let now=Instant::now();for e in self.banner.shown.borrow_mut().iter_mut(){e.at=now-age;}}
    #[cfg(test)]pub(crate) fn notice_fixture_pending(&self)->usize{self.banner.pending.borrow().len()}
    pub(crate) unsafe fn notice_rebuild(&self){
        let allowed=self.notice_allowed();
        #[cfg(test)]let hidden_fixture=crate::check::headless_popup_guard();
        #[cfg(not(test))]let hidden_fixture=false;
        let mut faces=if allowed{self.notice_faces()}else{vec![]};
        if allowed&&self.banner.test_popup.get().is_some_and(|at|self.resume.borrow().notices.popup_time.alive(at.elapsed())){
            faces.insert(0,Face{background:None,test:true,chat:0,topic:Topic::Main,quiet:false,target:Target{chat:0,message:0,topic:Topic::Main},generic:true,call:0,count:1,title:"Тест уведомлений".into(),sender:String::new(),body:"Локальный сигнал · в Telegram ничего не отправлено".into(),details:true,keys:vec![]});
        }
        faces.extend(self.background_popup_faces());faces.truncate(STACK);let mut state=0;let hr=if hidden_fixture{state=windows_sys::Win32::UI::Shell::QUNS_ACCEPTS_NOTIFICATIONS;0}else{windows_sys::Win32::UI::Shell::SHQueryUserNotificationState(&mut state)};if hr<0||state!=windows_sys::Win32::UI::Shell::QUNS_ACCEPTS_NOTIFICATIONS{faces.retain(|f|f.quiet&&self.active.get()&&state!=windows_sys::Win32::UI::Shell::QUNS_NOT_PRESENT);}
        if faces.is_empty(){self.notice_destroy_windows();return}
        let monitor=MonitorFromWindow(self.hwnd,MONITOR_DEFAULTTONEAREST);let mut mi:MONITORINFO=zeroed();mi.cbSize=std::mem::size_of::<MONITORINFO>()as u32;if GetMonitorInfoW(monitor,&mut mi)==0{self.notice_destroy_windows();return}let area=mi.rcWork;let work=[area.left,area.top,area.right,area.bottom];let dpi=GetDpiForWindow(self.hwnd).max(96)as i32;let s=|x|scale(x,dpi);
        let pad=s(14);let text_scale=crate::visual_system::text_scale();let theme=(rgb(0x232323),rgb(0xf2f2f2));let (want_w,want_h)=banner_size(dpi,text_scale);let width=want_w.min(area.right-area.left-pad*2);let height=want_h.min(area.bottom-area.top-pad*2);let gap=s(9);if width<s(210)||height<want_h{self.notice_destroy_windows();return}
        let mut point=POINT{x:client(self.hwnd).right,y:0};if ClientToScreen(self.hwnd,&mut point)==0{point=POINT{x:area.right,y:area.top};}
        let quiet_count=faces.iter().filter(|f|f.quiet).count()as i32;let stack_height=quiet_count*height+(quiet_count-1).max(0)*gap;
        let quiet_top=point.y.saturating_add(s(22)).clamp(area.top+pad,(area.bottom-pad-stack_height).max(area.top+pad));
        let mut quiet_index=0;let mut desktop_index=0;let mut placed:Vec<(Face,Placement)>=vec![];let foreground=self.active.get()&&IsWindowVisible(self.hwnd)!=0&&IsIconic(self.hwnd)==0;let (quiet_faces,desktop_faces):(Vec<_>,Vec<_>)=faces.into_iter().partition(|f|f.quiet&&foreground);
        // Quiet (owned) windows are positioned first; desktop banners don't
        // overlap them when the main window is near a monitor edge.
        for face in quiet_faces{let y=quiet_top+quiet_index*(height+gap);quiet_index+=1;if y+height>area.bottom-pad{continue}if let Some(rect)=notice_data::clamp_banner(work,point.x-width-pad,y,width,height,pad){placed.push((face,Placement{rect,dpi,theme,text_scale}));}}
        for face in desktop_faces{let mut chosen=None;while desktop_index<8{let y=area.bottom-pad-height-desktop_index*(height+gap);desktop_index+=1;if y<area.top+pad{break}let Some(rect)=notice_data::clamp_banner(work,area.right-pad-width,y,width,height,pad)else{break};if placed.iter().all(|(_,p)|!notice_data::banner_overlap(p.rect,rect)){chosen=Some(rect);break}}if let Some(rect)=chosen{placed.push((face,Placement{rect,dpi,theme,text_scale}));}}
        // Face equality alone is insufficient across monitor moves, DPI
        // changes, taskbar/work-area changes or a dragged parent window.
        let stable={let old=self.banner.windows.borrow();old.len()==placed.len()&&old.iter().zip(&placed).all(|(w,(face,shape))|{let mut r:RECT=zeroed();w.data.face==*face&&w.placement==*shape&&GetDpiForWindow(w.hwnd)as i32==shape.dpi&&GetWindowRect(w.hwnd,&mut r)!=0&&[r.left,r.top,r.right,r.bottom]==shape.rect})};if stable{return}
        self.notice_destroy_windows();let mut created=Vec::new();for (face,placement) in placed{let [left,top,right,bottom]=placement.rect;let width=right-left;let height=bottom-top;let (owner,ex)=if face.quiet&&self.active.get(){(self.hwnd,WS_EX_NOACTIVATE|WS_EX_TOOLWINDOW)}else{(null_mut(),WS_EX_NOACTIVATE|WS_EX_TOOLWINDOW|WS_EX_TOPMOST)};
            let hwnd=CreateWindowExW(ex,w!("STATIC"),w!("Hadal · Уведомление"),WS_POPUP|WS_CLIPCHILDREN,left,top,width,height,owner,null_mut(),GetModuleHandleW(null()),null());if hwnd.is_null(){continue}
            let token=self.banner.next()as usize;let data=Box::new(PaintData{owner:self.hwnd,token,face,fonts:Fonts::new(dpi)});if SetWindowSubclass(hwnd,Some(banner_proc),1,(&*data as *const PaintData)as usize)==0{DestroyWindow(hwnd);continue}let b=banner_layout(width,height,dpi,text_scale);
            let open=banner_button(hwnd,BUTTON_OPEN,"Открыть уведомление",b.open);let close=banner_button(hwnd,BUTTON_CLOSE,"Закрыть уведомление",b.close);
            if open.is_null()||close.is_null(){DestroyWindow(hwnd);continue}
            // Windows retains its native accessible children; never put the
            // message body/title into HWND captions or accessible labels.
            SendMessageW(open,WM_SETFONT,data.fonts.0[SUB]as usize,0);SendMessageW(close,WM_SETFONT,data.fonts.0[SUB]as usize,0);
            let region=CreateRoundRectRgn(0,0,width+1,height+1,s(15),s(15));if !region.is_null()&&SetWindowRgn(hwnd,region,0)==0{DeleteObject(region);}if !hidden_fixture{ShowWindow(hwnd,SW_SHOWNOACTIVATE);}created.push(Window{hwnd,data,placement});
        }self.banner.windows.replace(created);
    }
    pub unsafe fn dismiss_notice(&self,token:usize){let face=self.banner.windows.borrow().iter().find(|w|w.data.token==token).map(|w|w.data.face.clone());if let Some(f)=face{self.dismiss_face(&f);}}
    unsafe fn dismiss_face(&self,face:&Face){if face.test{self.banner.test_popup.set(None);if let Some(token)=self.banner.test_token.borrow_mut().take(){crate::toast_native::remove(&token);}self.notice_rebuild();self.notice_timer();return}if let Some(token)=&face.background{self.background_popup_dismiss(token);self.notice_rebuild();return}self.notice_remove(|e|face.keys.contains(&(e.group,e.id)));self.notice_rebuild();}
    pub(crate) fn notice_actions_available(&self)->bool{self.notice_allowed()&&!self.busy.get()&&!self.banner.windows.borrow().is_empty()}
    /// Explicit keyboard entry path without stealing focus on arrival. The
    /// menu captures exact IDs; a later arrival is never implicitly closed.
    pub(crate) unsafe fn notice_action_menu(&self){
        if !self.notice_actions_available(){return}
        let profile=self.profile();let faces=self.banner.windows.borrow().iter().map(|w|w.data.face.clone()).collect::<Vec<_>>();
        let mut rows=vec![];for (i,face) in faces.iter().enumerate(){rows.push((i*2+1,format!("Открыть уведомление {} · {} событий",i+1,face.count)));rows.push((i*2+2,format!("Закрыть уведомление {}",i+1)));if i+1<faces.len(){rows.push((0,String::new()));}}
        self.tray_restore();let g=self.geo.get();let was=self.busy.replace(true);let n=crate::popup::show(self.hwnd,&rows,g.s((g.w-310).max(0)),g.s(HEAD));self.busy.set(was||self.locked.get());
        if n==0||self.profile()!=profile||!self.notice_allowed(){return}
        let Some(face)=faces.get((n-1)/2)else{return};let still_live=self.banner.shown.borrow().iter().any(|e|face.keys.contains(&(e.group,e.id))&&e.target==face.target);
        self.dismiss_face(face);if n%2==1&&still_live{if face.call>0{self.open_notified_call(face.call);}else if !face.generic&&self.banner.rules.borrow().access(face.chat){self.notice_open_target(face.target);}}
    }
    fn notice_route_valid(&self,route:&Route)->bool{self.notice_allowed()&&self.profile().is_some_and(|p|p.id==route.profile)&&self.banner.rules.borrow().access(route.target.chat)&&!self.busy.get()&&self.ui.borrow().forward.is_empty()&&!self.ui.borrow().edit.as_ref().is_some_and(|e|e.sending)}
    pub unsafe fn open_notice(&self,token:usize){if token==0{self.hide_notice();return}let face=self.banner.windows.borrow().iter().find(|w|w.data.token==token).map(|w|w.data.face.clone());if let Some(token)=face.as_ref().and_then(|f|f.background.as_ref()){self.background_open(token);return}if !self.notice_allowed(){return}if let Some(call)=face.as_ref().map(|f|f.call).filter(|id|*id>0){self.dismiss_notice(token);self.tray_restore();self.open_notified_call(call);return}if face.as_ref().is_some_and(|f|f.generic||!self.banner.rules.borrow().access(f.chat)){self.dismiss_notice(token);self.tray_restore();return}let Some(target)=face.map(|f|f.target)else{return};self.dismiss_notice(token);self.notice_open_target(target);}
    unsafe fn notice_open_target(&self,target:Target){let Some(profile)=self.profile()else{return};let route=Route{token:self.banner.next(),profile:profile.id,target,phase:0,at:Instant::now()};if !self.notice_route_valid(&route){return}
        #[cfg(not(test))]self.tray_restore();
        #[cfg(test)]if !crate::check::headless_popup_guard(){self.tray_restore();}
        if self.panel.open(){self.close_settings();}self.banner.route.replace(Some(route.clone()));if !self.send(json!({"@type":"getMessage","chat_id":target.chat,"message_id":target.message,"@extra":{"op":"notice_open","token":route.token}})){self.banner.route.replace(None);return}SetTimer(self.hwnd,TIMER,300,None);}
    unsafe fn notice_navigate(&self,target:Target,scope:Option<crate::group_data::Scope>){
        if self.locked.get()||self.model.borrow().stream{return}
        if let Some(scope)=scope{self.open_scope(scope);}else{self.jump(target.chat,0,true);if self.model.borrow().current_id()!=Some(target.chat){return}let topic=if let Topic::Forum(t)=target.topic{t}else{0};if self.current_topic()!=topic{self.switch_topic(topic);}}
        let ok={let m=self.model.borrow();m.current_id()==Some(target.chat)&&m.selected().is_some_and(|c|match target.topic{Topic::Main=>c.forum.active==0&&c.forum.scope.is_none(),Topic::Forum(t)=>c.forum.active==t,Topic::Thread(t)=>c.forum.scope.as_ref().is_some_and(|s|!s.saved&&s.id==t),Topic::Saved(t)=>c.forum.scope.as_ref().is_some_and(|s|s.saved&&s.id==t)})};if !ok{return}
        let mut m=self.model.borrow_mut();let idx=m.active;m.chats[idx].position=Some((target.message,HEAD+64));m.chats[idx].highlight=target.message;drop(m);self.show_topics(false);self.open_chat(None,Some(target.chat));self.redraw();
    }
    pub unsafe fn notice_route_event(&self,v:&Value)->bool{
        let op=v["@extra"]["op"].as_str().unwrap_or_default();if !matches!(op,"notice_open"|"notice_forum"|"notice_thread"){return false}
        let route=self.banner.route.borrow().clone();let Some(mut route)=route.filter(|r|v["@extra"]["token"].as_u64()==Some(r.token))else{return true};if !self.notice_route_valid(&route){self.banner.route.replace(None);return true}let target=route.target;
        match op{
            "notice_open" if route.phase==0=>{if v["@type"]!="message"||!target.matches(v){self.banner.route.replace(None);self.alert("Сообщение удалено или доступ к нему изменился.");return true}match target.topic{
                Topic::Main=>{self.banner.route.replace(None);self.notice_navigate(target,None);},
                Topic::Forum(topic)=>{route.phase=1;self.banner.route.replace(Some(route.clone()));if !self.send(json!({"@type":"getForumTopic","chat_id":target.chat,"forum_topic_id":topic,"@extra":{"op":"notice_forum","token":route.token}})){self.banner.route.replace(None);}},
                Topic::Thread(_)=>{route.phase=2;self.banner.route.replace(Some(route.clone()));if !self.send(json!({"@type":"getMessageThread","chat_id":target.chat,"message_id":target.message,"@extra":{"op":"notice_thread","token":route.token}})){self.banner.route.replace(None);}},
                Topic::Saved(t)=>{self.banner.route.replace(None);self.notice_navigate(target,Some(crate::group_data::Scope{chat:target.chat,id:t,saved:true,title:"Избранное".into(),origin_chat:0,origin_message:0}));}
            }},
            "notice_forum" if route.phase==1=>{self.banner.route.replace(None);if let Topic::Forum(topic)=target.topic{if v["@type"]=="forumTopic"&&number(&v["info"]["chat_id"])==target.chat&&number(&v["info"]["forum_topic_id"])==i64::from(topic)&&v["info"]["is_hidden"]!=true{self.model.borrow_mut().topic_update(v);self.notice_navigate(target,None);}else{self.alert("Тема недоступна.");}}},
            "notice_thread" if route.phase==2=>{self.banner.route.replace(None);if let Topic::Thread(thread)=target.topic{if v["@type"]=="messageThreadInfo"&&number(&v["chat_id"])==target.chat&&number(&v["message_thread_id"])==thread{self.notice_navigate(target,Some(crate::group_data::Scope{chat:target.chat,id:thread,saved:false,title:"Обсуждение".into(),origin_chat:target.chat,origin_message:target.message}));}else{self.alert("Обсуждение недоступно.");}}},
            _=>{}
        }true
    }
}

#[test]fn banner_geometry_reads_at_multiple_dpi_and_text_scales(){
    let valid=|r:RECT,w,h|r.left>=0&&r.top>=0&&r.right<=w&&r.bottom<=h&&r.right>r.left&&r.bottom>r.top;
    for dpi in [96,120,144,192]{for text in [90,110,130]{
        let(w,h)=banner_size(dpi,text);let b=banner_layout(w,h,dpi,text);
        for r in [b.header,b.avatar,b.title,b.body,b.open,b.close]{assert!(valid(r,w,h),"{dpi}/{text}");}
        assert!(b.body.bottom<=b.open.top&&b.body.bottom<=b.close.top);assert!(b.open.right<b.close.left);
        assert!(b.open.bottom<=h-scale(10,dpi));assert!(b.open.bottom-b.open.top>=scale(30,dpi));
        assert!(b.body.bottom-b.body.top>=scale(27,dpi));
    }}
}
#[test]fn hidden_native_banner_has_accessible_buttons_and_exact_activation(){
    unsafe{
        let instance=GetModuleHandleW(null());
        let owner=CreateWindowExW(0,w!("STATIC"),null(),WS_POPUP,0,0,220,180,null_mut(),null_mut(),instance,null());
        let hwnd=CreateWindowExW(WS_EX_NOACTIVATE,w!("STATIC"),w!("Hadal · Уведомление"),WS_POPUP|WS_CLIPCHILDREN,0,0,350,160,owner,null_mut(),instance,null());assert!(!owner.is_null()&&!hwnd.is_null());
        let data=Box::new(PaintData{owner,token:123,face:Face{background:None,test:false,chat:1,topic:Topic::Main,quiet:false,target:Target{chat:1,message:22,topic:Topic::Main},generic:true,call:0,count:1,title:"Скрытое событие".into(),sender:String::new(),body:"Общий сигнал".into(),details:false,keys:vec![(4,9)]},fonts:Fonts::new(96)});
        assert_ne!(SetWindowSubclass(hwnd,Some(banner_proc),1,(&*data as *const PaintData)as usize),0);
        let b=banner_layout(350,160,96,100);let open=banner_button(hwnd,BUTTON_OPEN,"Открыть уведомление",b.open);let close=banner_button(hwnd,BUTTON_CLOSE,"Закрыть уведомление",b.close);assert!(!open.is_null()&&!close.is_null());
        let label=|child|{let mut buf=[0u16;80];let n=GetWindowTextW(child,buf.as_mut_ptr(),buf.len()as i32);String::from_utf16_lossy(&buf[..n as usize])};
        assert_eq!(label(open),"Открыть уведомление");assert_eq!(label(close),"Закрыть уведомление");
        assert_ne!(GetWindowLongPtrW(open,GWL_STYLE)as u32&WS_TABSTOP,0);assert_ne!(GetWindowLongPtrW(close,GWL_STYLE)as u32&WS_TABSTOP,0);
        assert_eq!(IsWindowVisible(hwnd),0);
        SendMessageW(close,WM_KEYDOWN,VK_ESCAPE as usize,0);
        let mut msg:MSG=zeroed();assert_ne!(PeekMessageW(&mut msg,hwnd,WM_COMMAND,WM_COMMAND,PM_REMOVE),0);DispatchMessageW(&msg);
        assert_ne!(PeekMessageW(&mut msg,owner,DISMISS,DISMISS,PM_REMOVE),0);assert_eq!(msg.wParam,123);
        SendMessageW(hwnd,WM_COMMAND,BUTTON_OPEN as usize,open as isize);
        assert_ne!(PeekMessageW(&mut msg,owner,OPEN,OPEN,PM_REMOVE),0);assert_eq!(msg.wParam,123);
        DestroyWindow(hwnd);DestroyWindow(owner);
    }
}
