use super::*;
use crate::live::number;
use serde_json::{json, Value};
use std::collections::HashMap;
pub const OPEN: u32 = WM_APP + 191;
pub const TIMER: usize = crate::timer_ids::NOTICE;

pub use crate::notice_data::auth;
pub fn preview(chat: i64, text: &str) -> String {
    if auth(chat, text) {
        "Служебное сообщение · код скрыт".into()
    } else {
        text.chars().take(100).collect()
    }
}
#[derive(Default, Clone)]
pub struct Prefs {
    pub enabled: bool,
    pub stream: bool,
    /// Existing profiles used generic banners. Showing message details is a
    /// separate, explicit preference and never overrides Telegram's preview bit.
    pub content: bool,
    modes: HashMap<i64, u8>,
}
impl Prefs {
    pub fn value(&self) -> Value {json!({"enabled":self.enabled,"stream":self.stream,"content":self.content,"modes":self.modes})}
    pub fn parse(v:&Value)->Self{Self{enabled:v["enabled"]==true,stream:v["stream"]==true,content:v["content"]==true,modes:serde_json::from_value(v["modes"].clone()).unwrap_or_default()}}
}
use crate::notice_data::{self,Decision,Target,Topic};
use std::time::{Duration,Instant};
pub const DISMISS:u32=WM_APP+194;
const STACK:usize=3;
const QUEUE:usize=32;
#[derive(Clone)]struct Entry{
    group:i64,id:i64,target:Target,settings_chat:i64,server_preview:bool,sensitive:bool,silent:bool,
    sender:i64,sender_chat:bool,body:String,at:Instant,
}
#[derive(Clone,Debug,PartialEq,Eq)]struct Face{chat:i64,topic:Topic,quiet:bool,target:Target,count:usize,title:String,sender:String,body:String,details:bool}
struct PaintData{owner:HWND,token:usize,face:Face}
struct Window{hwnd:HWND,data:Box<PaintData>}
#[derive(Clone)]struct Route{token:u64,profile:String,target:Target,phase:u8,at:Instant}
#[derive(Default)]pub struct Banner{
    pub tray:crate::tray::State,
    pub(crate) session_locked:Cell<bool>,
    rules:RefCell<notice_data::Rules>,pending:RefCell<Vec<Entry>>,shown:RefCell<Vec<Entry>>,windows:RefCell<Vec<Window>>,
    requests:RefCell<HashMap<String,Instant>>,route:RefCell<Option<Route>>,serial:Cell<u64>,
}
fn ttl()->Duration{Duration::from_secs(7)}
fn pending_ttl()->Duration{Duration::from_secs(6)}
impl Banner{fn next(&self)->u64{let n=self.serial.get().wrapping_add(1).max(1);self.serial.set(n);n}}
unsafe extern "system" fn banner_proc(hwnd:HWND,msg:u32,_wp:usize,lp:isize,id:usize,data:usize)->isize{
    let ptr=data as *const PaintData;if ptr.is_null(){return DefSubclassProc(hwnd,msg,_wp,lp)}let v=&*ptr;
    match msg{
        WM_MOUSEACTIVATE=>MA_NOACTIVATE as isize,
        WM_LBUTTONUP|WM_RBUTTONUP=>{let dpi=GetDpiForWindow(hwnd).max(96)as i32;let r=client(hwnd);let x=lp as i16 as i32;let y=(lp>>16)as i16 as i32;let close=msg==WM_RBUTTONUP||x>=r.right-scale(38,dpi)&&y<=scale(38,dpi);PostMessageW(v.owner,if close{DISMISS}else{OPEN},v.token,0);0},
        WM_PAINT=>{
            let mut ps:PAINTSTRUCT=zeroed();let dc=BeginPaint(hwnd,&mut ps);let r=client(hwnd);let dpi=GetDpiForWindow(hwnd).max(96)as i32;let fonts=Fonts::new(dpi);let s=|x|scale(x,dpi);let face=&v.face;
            SetDCBrushColor(dc,rgb(0x24272d));FillRect(dc,&r,GetStockObject(DC_BRUSH));SetDCBrushColor(dc,rgb(0x5ca6df));FillRect(dc,&RECT{left:0,top:s(4),right:s(3),bottom:r.bottom-s(4)},GetStockObject(DC_BRUSH));
            SetBkMode(dc,TRANSPARENT as i32);let old=SelectObject(dc,fonts.0[SMALL]);let draw=|text:&str,mut area:RECT,font:usize,color:u32,flags:u32|{SelectObject(dc,fonts.0[font]);SetTextColor(dc,rgb(color));let text:Vec<u16>=text.encode_utf16().collect();if !text.is_empty(){DrawTextW(dc,text.as_ptr(),text.len()as i32,&mut area,flags|DT_NOPREFIX);}};
            let header=if face.count>1{format!("Hadal · {} сообщений",face.count)}else{"Hadal · Новое сообщение".into()};draw(&header,RECT{left:s(16),top:s(7),right:r.right-s(40),bottom:s(26)},SMALL,0x9eb8d1,DT_SINGLELINE|DT_END_ELLIPSIS|DT_VCENTER);
            draw("×",RECT{left:r.right-s(33),top:s(5),right:r.right-s(9),bottom:s(28)},BOLD,0xbfc9d4,DT_CENTER|DT_SINGLELINE|DT_VCENTER);
            let avatar=RECT{left:s(16),top:s(35),right:s(53),bottom:s(72)};let brush=SelectObject(dc,GetStockObject(DC_BRUSH));let pen=SelectObject(dc,GetStockObject(NULL_PEN));SetDCBrushColor(dc,rgb(0x38516b));Ellipse(dc,avatar.left,avatar.top,avatar.right,avatar.bottom);SelectObject(dc,pen);SelectObject(dc,brush);
            let letters=if face.details{crate::live::initials(&face.title)}else{"H".into()};draw(&letters,avatar,BOLD,0xe6f3ff,DT_SINGLELINE|DT_VCENTER|DT_CENTER);
            let primary=RECT{left:s(64),top:s(29),right:r.right-s(15),bottom:s(51)};draw(&face.title,primary,BOLD,0xf0f2f5,DT_SINGLELINE|DT_END_ELLIPSIS|DT_VCENTER);
            let body=if face.sender.is_empty(){face.body.clone()}else{format!("{}: {}",face.sender,face.body)};draw(&body,RECT{left:s(64),top:s(53),right:r.right-s(15),bottom:r.bottom-s(10)},SUB,0xd0d7df,DT_WORDBREAK|DT_END_ELLIPSIS|DT_EDITCONTROL);
            SelectObject(dc,old);EndPaint(hwnd,&ps);0
        },
        WM_NCDESTROY=>{windows_sys::Win32::UI::Shell::RemoveWindowSubclass(hwnd,Some(banner_proc),id);DefSubclassProc(hwnd,msg,_wp,lp)},
        _=>DefSubclassProc(hwnd,msg,_wp,lp)
    }
}
impl App {
    fn notice_allowed(&self)->bool{let m=self.model.borrow();let r=self.resume.borrow();!self.locked.get()&&!self.banner.session_locked.get()&&m.ready&&!m.bot&&!m.stream&&!m.demo&&r.loaded&&r.notices.enabled&&self.profile().is_some()}
    pub unsafe fn sync_notices(&self){
        self.hide_notice();let r=self.resume.borrow();let mut m=self.model.borrow_mut();m.stream=r.notices.stream;let stream=m.stream;
        if stream{if let Ok(mut ui)=self.ui.try_borrow_mut(){ui.revealed.clear();ui.media_revealed.clear();}}
        let on=!m.bot&&m.ready&&r.notices.enabled&&!stream&&!self.locked.get()&&!self.banner.session_locked.get();
        if !m.bot&&m.ready{self.send(json!({"@type":"setOption","name":"notification_group_count_max","value":{"@type":"optionValueInteger","value":if on{10}else{0}}}));}
        drop(m);drop(r);if on{for scope in notice_data::Scope::ALL{self.send(notice_data::scope_request(scope));}}
        if stream{self.audio_stop();if self.ui.borrow().zoom.is_some(){self.dismiss();}}
        self.tray_refresh(true);
    }
    pub unsafe fn notice_pref(&self,action:usize,chat:Option<i64>){let old=self.resume.borrow().notices.clone();{let mut r=self.resume.borrow_mut();let n=&mut r.notices;match action{406=>n.enabled=!n.enabled,407=>n.stream=!n.stream,418=>n.content=!n.content,1..=3=>if let Some(id)=chat{n.modes.insert(id,(action-1)as u8);},_=>return}}if !self.resume.borrow().loaded||self.checkpoint().is_err(){self.resume.borrow_mut().notices=old;self.alert("Не удалось сохранить настройки уведомлений.");return}self.sync_notices();self.redraw();}
    pub unsafe fn notice_menu(&self,chat:i64,x:i32,y:i32){let mode=self.resume.borrow().notices.modes.get(&chat).copied().unwrap_or_default();let items=["Обычные","Тихие · только в окне","Отключены"].iter().enumerate().map(|(i,name)|(i+1,format!("{}{}",if i==mode as usize{"✓ "}else{""},name))).collect::<Vec<_>>();let g=self.geo.get();self.busy.set(true);let n=popup::show(self.hwnd,&items,g.s(x),g.s(y));self.busy.set(false);self.notice_pref(n,Some(chat));}
    unsafe fn notice_destroy_windows(&self){let olds=self.banner.windows.replace(vec![]);for Window{hwnd,data:_data} in olds{if IsWindow(hwnd)!=0{DestroyWindow(hwnd);}}}
    pub unsafe fn hide_notice(&self){KillTimer(self.hwnd,TIMER);self.banner.pending.borrow_mut().clear();self.banner.shown.borrow_mut().clear();self.banner.requests.borrow_mut().clear();self.banner.route.replace(None);self.notice_destroy_windows();}
    /// OS session lock is independent of the optional local PIN. Never leave
    /// preview windows or a notification activation pending while Windows is locked.
    pub unsafe fn notice_session_lock(&self,locked:bool){self.banner.session_locked.set(locked);self.hide_notice();self.sync_notices();self.tray_refresh(true);}
    pub unsafe fn notice_disconnect(&self){self.hide_notice();self.banner.rules.replace(Default::default());self.banner.tray.unread.set(None);self.tray_refresh(true);}
    pub unsafe fn notice_hide_quiet(&self){let quiet=|e:&Entry|!e.silent&&self.resume.borrow().notices.modes.get(&e.target.chat).copied().unwrap_or_default()!=1;self.banner.pending.borrow_mut().retain(quiet);self.banner.shown.borrow_mut().retain(quiet);self.notice_rebuild();}
    fn notice_visible_here(&self,target:Target)->bool{let m=self.model.borrow();if !self.active.get()||m.current_id()!=Some(target.chat)||self.scroll.get()!=0||unsafe{IsWindowVisible(self.hwnd)==0||IsIconic(self.hwnd)!=0}{return false}let Some(c)=m.selected()else{return false};match target.topic{Topic::Main=>c.forum.active==0&&c.forum.scope.is_none(),Topic::Forum(t)=>c.forum.active==t,Topic::Thread(t)=>c.forum.scope.as_ref().is_some_and(|s|!s.saved&&s.id==t),Topic::Saved(t)=>c.forum.scope.as_ref().is_some_and(|s|s.saved&&s.id==t)}}
    fn notice_mode(&self,e:&Entry)->Option<bool>{let n=self.resume.borrow().notices.modes.get(&e.target.chat).copied().unwrap_or_default();let quiet=e.silent||n==1;if n>=2||quiet&&(!self.active.get()||unsafe{IsWindowVisible(self.hwnd)==0||IsIconic(self.hwnd)!=0}){None}else{Some(quiet)}}
    fn notice_entry(&self,v:&Value,chat:i64,settings_chat:i64,group:i64,now:Instant)->Option<Entry>{
        if group<=0||v["id"].as_i64().is_none_or(|n|n<=0)||v["type"]["@type"]!="notificationTypeNewMessage"{return None}
        let msg=&v["type"]["message"];let target=Target::from_message(msg,chat)?;let msg=dialogs::message(msg)?;let text=crate::rich::preview_message(&msg);let sensitive=auth(chat,&text);let can_preview=v["type"]["show_preview"]==true&&self.resume.borrow().notices.content&&!sensitive;
        Some(Entry{group,id:number(&v["id"]),target,settings_chat,server_preview:can_preview,sensitive,silent:v["is_silent"]==true,sender:msg.sender,sender_chat:msg.sender_is_chat,body:if can_preview{notice_data::safe_text(&text,160)}else{String::new()},at:now})
    }
    fn notice_remove(&self,mut removed:impl FnMut(&Entry)->bool){self.banner.pending.borrow_mut().retain(|e|!removed(e));self.banner.shown.borrow_mut().retain(|e|!removed(e));}
    pub unsafe fn notify(&self,v:&Value){let chat=number(&v["chat_id"]);let group=number(&v["notification_group_id"]);let ids=v["removed_notification_ids"].as_array();self.notice_remove(|e|e.group==group&&(v["total_count"]==0||ids.is_some_and(|ids|ids.iter().any(|id|number(id)==e.id))));
        if !self.notice_allowed(){self.hide_notice();return}let settings_chat=number(&v["notification_settings_chat_id"]);if settings_chat==0{self.notice_rebuild();return}
        let now=Instant::now();let unix=crate::date_ui::now();let mut queue=self.banner.pending.borrow_mut();for item in v["added_notifications"].as_array().into_iter().flatten().rev().take(QUEUE).collect::<Vec<_>>().into_iter().rev(){
            let date=number(&item["date"]);if date<=0||date<unix-120||date>unix+120{continue}
            if let Some(e)=self.notice_entry(item,chat,settings_chat,group,now){if self.notice_mode(&e).is_some()&&!self.notice_visible_here(e.target)&&!queue.iter().any(|x|x.group==e.group&&x.id==e.id)&&!self.banner.shown.borrow().iter().any(|x|x.group==e.group&&x.id==e.id){queue.push(e);}}
        }if queue.len()>QUEUE{let drop=queue.len()-QUEUE;queue.drain(..drop);}drop(queue);self.notice_tick();
    }
    pub unsafe fn notice_metadata(&self,v:&Value){
        if let Some(count)=notice_data::tray_count(v){self.banner.tray.unread.set(Some(count));self.tray_refresh(false);}
        self.banner.rules.borrow_mut().event(v,Instant::now());let ty=v["@type"].as_str().unwrap_or_default();
        match ty{
            "updateDeleteMessages"=>{let chat=number(&v["chat_id"]);let ids=v["message_ids"].as_array();let lost=|t:Target|t.chat==chat&&ids.is_some_and(|ids|ids.iter().any(|id|number(id)==t.message));self.notice_remove(|e|lost(e.target));if self.banner.route.borrow().as_ref().is_some_and(|r|lost(r.target)){self.banner.route.replace(None);}},
            "updateMessageContent"|"updateMessageEdited"=>{let chat=number(&v["chat_id"]);let id=number(&v["message_id"]);self.notice_remove(|e|e.target.chat==chat&&e.target.message==id);},
            "updateNotification"=>{let group=number(&v["notification_group_id"]);let id=number(&v["notification"]["id"]);let old=self.banner.shown.borrow().iter().chain(self.banner.pending.borrow().iter()).find(|e|e.group==group&&e.id==id).cloned();if let Some(old)=old{self.notice_remove(|e|e.group==group&&e.id==id);if let Some(mut e)=self.notice_entry(&v["notification"],old.target.chat,old.settings_chat,group,old.at).filter(|e|e.target==old.target){e.at=old.at;self.banner.pending.borrow_mut().push(e);}}},
            "updateActiveNotifications"=>{/* no replay of old notifications when connecting */},_=>{}
        }
        if matches!(ty,"updateChatNotificationSettings"|"updateScopeNotificationSettings"|"updateChatHasProtectedContent"|"updateChatMessageAutoDeleteTime"|"updateSupergroup"|"updateBasicGroup"|"updateForumTopic"|"updateMessageContent"|"updateMessageEdited"|"updateDeleteMessages"|"updateNotification")&&!self.banner.shown.borrow().is_empty(){self.notice_tick();}else if !self.banner.windows.borrow().is_empty()&&self.banner.shown.borrow().is_empty(){self.notice_rebuild();}
    }
    unsafe fn notice_requests(&self,e:&Entry,now:Instant){let reqs=self.banner.rules.borrow().requests(e.target,e.settings_chat);let mut sent=self.banner.requests.borrow_mut();sent.retain(|_,at|now.saturating_duration_since(*at)<Duration::from_secs(8));for req in reqs{let key=req.to_string();if sent.len()<32&&!sent.contains_key(&key)&&self.send(req){sent.insert(key,now);}}}
    pub unsafe fn notice_tick(&self){
        if !self.notice_allowed(){self.hide_notice();return}
        let now=Instant::now();let entries=self.banner.pending.replace(vec![]);let mut waiting=vec![];let mut accepted=vec![];
        for e in entries{if now.saturating_duration_since(e.at)>=pending_ttl()||self.notice_mode(&e).is_none()||self.notice_visible_here(e.target){continue}let decision=self.banner.rules.borrow().decision(e.target,e.settings_chat,e.server_preview,now);match decision{Decision::Deny=>{},Decision::Pending=>{self.notice_requests(&e,now);waiting.push(e)},Decision::Allow{..}=>{if self.model.borrow().ids.contains_key(&e.target.chat){accepted.push(e)}else{self.notice_requests(&e,now);waiting.push(e)}}}}
        self.banner.pending.replace(waiting);let mut shown=self.banner.shown.borrow_mut();shown.retain(|e|now.saturating_duration_since(e.at)<ttl()&&self.notice_mode(e).is_some()&&!self.notice_visible_here(e.target)&&matches!(self.banner.rules.borrow().decision(e.target,e.settings_chat,e.server_preview,now),Decision::Allow{..}));shown.extend(accepted);if shown.len()>QUEUE{let n=shown.len()-QUEUE;shown.drain(..n);}drop(shown);
        if self.banner.route.borrow().as_ref().is_some_and(|r|now.saturating_duration_since(r.at)>Duration::from_secs(15)){self.banner.route.replace(None);}
        self.notice_rebuild();if !self.banner.shown.borrow().is_empty()||!self.banner.pending.borrow().is_empty()||self.banner.route.borrow().is_some(){SetTimer(self.hwnd,TIMER,300,None);}else{KillTimer(self.hwnd,TIMER);}
    }
    fn notice_faces(&self)->Vec<Face>{
        let now=Instant::now();let m=self.model.borrow();let content=self.resume.borrow().notices.content;
        let shown=self.banner.shown.borrow();let eligible=shown.iter().filter_map(|e|{let quiet=self.notice_mode(e)?;if let Decision::Allow{preview}=self.banner.rules.borrow().decision(e.target,e.settings_chat,e.server_preview,now){Some((e,quiet,preview))}else{None}}).collect::<Vec<_>>();
        let keys=eligible.iter().map(|(e,q,_)|(e.target,*q)).collect::<Vec<_>>();
        notice_data::stack(&keys,STACK).into_iter().map(|(index,count)|{let (e,quiet,preview)=eligible[index];let details=notice_data::details_allowed(content,e.server_preview,preview,e.sensitive);
            let (title,sender,body)=if details{let title=m.ids.get(&e.target.chat).and_then(|i|m.chats.get(*i)).map(|c|{let topic=if let Topic::Forum(t)=e.target.topic{c.forum.topics.iter().find(|x|x.id==t).map(|t|format!(" · {}",t.name)).unwrap_or_default()}else{String::new()};format!("{}{}",c.name,topic)}).unwrap_or_else(||"Чат Telegram".into());let sender=if e.sender_chat{m.ids.get(&e.sender).and_then(|i|m.chats.get(*i)).map(|c|c.name.as_str()).unwrap_or("")}else{m.users.get(&e.sender).map(String::as_str).unwrap_or("")};(notice_data::safe_text(&title,90),if sender==title{"".into()}else{notice_data::safe_text(sender,60)},if e.body.is_empty(){"Новое сообщение".into()}else{e.body.clone()})}else{(if e.sensitive{"Служебное сообщение".into()}else{"Новое сообщение".into()},String::new(),"Открыть Hadal →".into())};Face{chat:e.target.chat,topic:e.target.topic,quiet,target:e.target,count,title,sender,body,details}
        }).collect()
    }
    unsafe fn notice_rebuild(&self){
        if !self.notice_allowed(){self.notice_destroy_windows();return}
        let mut faces=self.notice_faces();let mut state=0;let hr=windows_sys::Win32::UI::Shell::SHQueryUserNotificationState(&mut state);if hr<0||state!=windows_sys::Win32::UI::Shell::QUNS_ACCEPTS_NOTIFICATIONS{faces.retain(|f|f.quiet&&self.active.get()&&state!=windows_sys::Win32::UI::Shell::QUNS_NOT_PRESENT);}
        // Do not recreate stable windows on each timer tick.
        if self.banner.windows.borrow().iter().map(|w|&w.data.face).eq(faces.iter()){return}
        self.notice_destroy_windows();if faces.is_empty(){return}
        let monitor=MonitorFromWindow(self.hwnd,MONITOR_DEFAULTTONEAREST);let mut mi:MONITORINFO=zeroed();mi.cbSize=std::mem::size_of::<MONITORINFO>()as u32;if GetMonitorInfoW(monitor,&mut mi)==0{return}let area=mi.rcWork;let dpi=GetDpiForWindow(self.hwnd).max(96)as i32;let s=|x|scale(x,dpi);
        let width=s(348).min(area.right-area.left-s(20)).max(s(180));let height=s(110);let mut desktop=0;let mut quiet=0;
        let mut created=Vec::new();for face in faces{let (right,bottom,owner,ex)=if face.quiet{let mut point=POINT{x:client(self.hwnd).right,y:0};ClientToScreen(self.hwnd,&mut point);let y=point.y+s(22)+quiet*(height+s(8))+height;quiet+=1;(point.x,y,self.hwnd,WS_EX_NOACTIVATE|WS_EX_TOOLWINDOW)}else{let y=area.bottom-s(15)-desktop*(height+s(9));desktop+=1;(area.right,y,null_mut(),WS_EX_NOACTIVATE|WS_EX_TOOLWINDOW|WS_EX_TOPMOST)};
            let top=bottom-height;if top<area.top||bottom>area.bottom{continue}
            let hwnd=CreateWindowExW(ex,w!("STATIC"),w!("Hadal"),WS_POPUP,right-width-s(14),top,width,height,owner,null_mut(),GetModuleHandleW(null()),null());if hwnd.is_null(){continue}
            let token=self.banner.next()as usize;let data=Box::new(PaintData{owner:self.hwnd,token,face});if SetWindowSubclass(hwnd,Some(banner_proc),1,(&*data as *const PaintData)as usize)==0{DestroyWindow(hwnd);continue}let region=CreateRoundRectRgn(0,0,width+1,height+1,s(15),s(15));if !region.is_null()&&SetWindowRgn(hwnd,region,0)==0{DeleteObject(region);}ShowWindow(hwnd,SW_SHOWNOACTIVATE);created.push(Window{hwnd,data});
        }self.banner.windows.replace(created);
    }
    pub unsafe fn dismiss_notice(&self,token:usize){let face=self.banner.windows.borrow().iter().find(|w|w.data.token==token).map(|w|w.data.face.clone());if let Some(f)=face{self.notice_remove(|e|e.target.chat==f.chat&&e.target.topic==f.topic);self.notice_rebuild();}}
    fn notice_route_valid(&self,route:&Route)->bool{self.notice_allowed()&&self.profile().is_some_and(|p|p.id==route.profile)&&self.banner.rules.borrow().access(route.target.chat)&&!self.busy.get()&&self.ui.borrow().forward.is_empty()&&!self.ui.borrow().edit.as_ref().is_some_and(|e|e.sending)}
    pub unsafe fn open_notice(&self,token:usize){if token==0{self.hide_notice();return}let target=self.banner.windows.borrow().iter().find(|w|w.data.token==token).map(|w|w.data.face.target);let (Some(target),Some(profile))=(target,self.profile())else{return};let route=Route{token:self.banner.next(),profile:profile.id,target,phase:0,at:Instant::now()};if !self.notice_route_valid(&route){return}self.dismiss_notice(token);self.tray_restore();if self.panel.open(){self.close_settings();}self.banner.route.replace(Some(route.clone()));if !self.send(json!({"@type":"getMessage","chat_id":target.chat,"message_id":target.message,"@extra":{"op":"notice_open","token":route.token}})){self.banner.route.replace(None);return}SetTimer(self.hwnd,TIMER,300,None);}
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
