//! Native call lifecycle: TDLib authentication, identities and authorization;
//! NTgCalls real media transport. Only explicit local actions can start capture.
use super::*;
use crate::{calls_data as data,calls_worker::{self,Worker,Event,Command,Mode,Catalog,Selection,DeviceKind}};
use serde_json::{json,Value};
use std::{collections::{BTreeMap,BTreeSet,VecDeque},sync::{Arc,atomic::{AtomicU64,AtomicBool,Ordering},mpsc},time::{Duration,Instant}};
static NEXT:AtomicU64=AtomicU64::new(1);
#[derive(Clone,Copy,PartialEq,Eq)]enum Phase{Incoming,Checking,Preparing,Joining,Ringing,Exchanging,Connecting,Connected,Ending}
struct Peer {user:i64,id:Option<i32>,outgoing:bool,video:bool,signaling:VecDeque<Vec<u8>>,emojis:Vec<String>}
struct Conference {input:Option<Value>,me:i64,members:BTreeSet<i64>,generation:i32,emojis:Vec<String>,invite:String,join_payload:String,verified_info:bool,media_connected:bool,seen_self:bool,early:VecDeque<(i32,Value)>}
impl Conference{fn new(input:Option<Value>,me:i64)->Self{Self{input,me,members:BTreeSet::new(),generation:-1,emojis:vec![],invite:String::new(),join_payload:String::new(),verified_info:false,media_connected:false,seen_self:false,early:VecDeque::new()}}fn ready(&self)->bool{self.verified_info&&self.members.contains(&self.me)}}
impl Drop for Conference{fn drop(&mut self){if let Some(mut input)=self.input.take(){config::clear_value(&mut input);}config::wipe(&mut self.invite);config::wipe(&mut self.join_payload);for(_,mut update)in self.early.drain(..){config::clear_value(&mut update);}}}
struct Room {conference:Option<Conference>,chat:i64,id:Option<i32>,identity:Value,invite_hash:String,invite_username:String,live_story:bool,story_id:i32,story_protected:bool,story_open:bool,info:Value,participants:BTreeMap<i64,Value>,mode:i32,video_sources:Vec<(i64,String,u32)>,sources_dirty:bool,last_sources:Instant,loaded_at:Instant,segments:BTreeMap<u64,(data::Segment,Instant)>,timestamp_pending:bool,mute_pending:Option<bool>,camera_pending:Option<bool>,join_pending:bool,focus_owner:Option<i64>}
impl Room{fn new(chat:i64)->Self{Self{conference:None,chat,id:None,identity:Value::Null,invite_hash:String::new(),invite_username:String::new(),live_story:false,story_id:0,story_protected:false,story_open:false,info:Value::Null,participants:BTreeMap::new(),mode:0,video_sources:vec![],sources_dirty:false,last_sources:Instant::now(),loaded_at:Instant::now()-Duration::from_secs(2),segments:BTreeMap::new(),timestamp_pending:false,mute_pending:None,camera_pending:None,join_pending:false,focus_owner:None}}fn me(&self)->Option<&Value>{self.participants.values().find(|p|p["is_current_user"]==true)}fn can_unmute(&self)->bool{self.conference.as_ref().is_none_or(Conference::ready)&&!self.live_story&&self.mode==1&&self.me().map_or(self.info["mute_new_participants"]==false,|p|p["can_unmute_self"]==true||p["is_muted_for_all_users"]==false)}fn can_video(&self)->bool{self.conference.as_ref().is_none_or(Conference::ready)&&!self.live_story&&self.mode==1&&self.info["can_enable_video"]==true}}
impl Drop for Room{fn drop(&mut self){config::wipe(&mut self.invite_hash);config::wipe(&mut self.invite_username);config::clear_value(&mut self.info);}}
fn room_info(v:&Value)->Value{let mut out=json!({"@type":"groupCall"});for k in ["is_active","is_joined","need_rejoin","can_enable_video","is_my_video_enabled","mute_new_participants","loaded_all_participants","participant_count","is_rtmp_stream","is_video_chat","is_live_story","is_owned"]{out[k]=v[k].clone();}out}
enum Target{Peer(Peer),Room(Room)}
#[derive(Clone)]enum Retry{Peer(i64,bool),Room(i64),RoomLink(String,String),LiveStory(i64,i32,i32,bool),Conference(Option<Value>)}
impl Retry{fn wipe(&mut self){match self{Self::RoomLink(user,hash)=>{config::wipe(user);config::wipe(hash);},Self::Conference(Some(v))=>config::clear_value(v),_=>{}}}}
// A single user-selected screen source, never persisted. Stop may race the
// server's start reply; UI retains the exact serial until both transports close.
struct ScreenShare{serial:u64,stop:Arc<AtomicBool>,guard:Option<calls_worker::screen::PrivacyGuard>,active:bool,stopping:bool,native_done:bool,td_pending:bool,td_joined:bool,td_ending:bool,since:Instant,seen_participant:bool}
impl Drop for ScreenShare{fn drop(&mut self){self.stop.store(true,Ordering::Release);}}
impl ScreenShare{fn new(serial:u64,guard:Option<calls_worker::screen::PrivacyGuard>)->Self{Self{serial,stop:Arc::new(AtomicBool::new(false)),guard,active:false,stopping:false,native_done:false,td_pending:false,td_joined:false,td_ending:false,since:Instant::now(),seen_participant:false}}fn finished(&self)->bool{self.stopping&&self.native_done&&!self.td_pending&&!self.td_joined&&!self.td_ending}}
fn share_payload(payload:&str)->Option<i32>{if payload.is_empty()||payload.len()>65536{return None}let v=serde_json::from_str::<Value>(payload).ok()?;let ssrc=i32::try_from(v["ssrc"].as_i64()?).ok()?;(ssrc!=0&&v["ufrag"].as_str().is_some_and(|x|!x.is_empty())&&v["pwd"].as_str().is_some_and(|x|!x.is_empty())).then_some(ssrc)}
struct Active{profile:profiles::Profile,token:u64,target:Target,phase:Phase,since:Instant,connected:Option<Instant>,worker:Option<Worker>,muted:bool,camera:bool,devices:Selection,device_ui:devices_ui::Devices,share:Option<ScreenShare>,note:String,request_sent:bool,end_sent:bool,retry_allowed:bool,ring:Instant}
impl Active{
    fn phase(&mut self,p:Phase){self.phase=p;self.since=Instant::now();}
    fn new(profile:profiles::Profile,target:Target,phase:Phase)->Self{let group=matches!(target,Target::Room(_));Self{profile,token:NEXT.fetch_add(1,Ordering::Relaxed),target,phase,since:Instant::now(),connected:None,worker:None,muted:group,camera:false,devices:Selection::default(),device_ui:devices_ui::Devices::default(),share:None,note:String::new(),request_sent:false,end_sent:false,retry_allowed:true,ring:Instant::now()-Duration::from_secs(4)}}
    fn label(&self)->&'static str{match self.phase{Phase::Incoming=>if matches!(&self.target,Target::Peer(p) if p.video){"Входящий видеозвонок"}else{"Входящий звонок"},Phase::Checking|Phase::Preparing=>"Подготовка звонка…",Phase::Joining=>"Вхожу в комнату…",Phase::Ringing=>"Ожидаем ответа…",Phase::Exchanging=>"Проверяю ключи…",Phase::Connecting=>"Медиасоединение…",Phase::Connected=>if matches!(&self.target,Target::Room(r) if r.conference.is_some()){"E2E-конференция"}else if matches!(&self.target,Target::Room(r) if r.mode>=2||r.live_story){"Трансляция · зритель"}else if matches!(self.target,Target::Room(_)){"Голосовая комната"}else if matches!(&self.target,Target::Peer(p) if p.video){if self.camera{"Видеозвонок"}else{"Видеозвонок · без камеры"}}else{"Голосовой звонок"},Phase::Ending=>"Завершаю…"}}
    fn retry(&self)->Retry{match &self.target{Target::Peer(p)=>Retry::Peer(p.user,p.video),Target::Room(r)=>if let Some(c)=&r.conference{Retry::Conference(c.input.clone().or_else(||data::conference_slug(&c.invite).map(|_|json!({"@type":"inputGroupCallLink","link":c.invite}))))}else if !r.invite_username.is_empty(){Retry::RoomLink(r.invite_username.clone(),r.invite_hash.clone())}else if r.live_story{Retry::LiveStory(r.chat,r.id.unwrap_or(0),r.story_id,r.story_protected)}else{Retry::Room(r.chat)}}}
    fn share_allowed(&self)->bool{self.phase==Phase::Connected&&self.worker.is_some()&&match &self.target{Target::Peer(_)=>true,Target::Room(r)=>r.can_video()&&r.id.is_some()&&r.info["is_joined"]==true}}
    fn group(&self)->bool{matches!(self.target,Target::Room(_))}
    fn current(&self,p:&profiles::Profile)->bool{self.profile==*p}
}
const CALL_TITLE:usize=100;const CALL_STATUS:usize=101;const CALL_DETAIL:usize=102;const CALL_PARTICIPANTS_LABEL:usize=103;const CALL_PARTICIPANTS:usize=104;const CALL_CODE:usize=105;
#[derive(Default)]
struct CallUi {
    fonts:Option<Fonts>,dpi:i32,scale:u16,palette:Option<(u32,u32)>,
    layout:ui_data::Layout,last_sync:Option<Instant>,
    participants:Vec<surface::Participant>,selected:Option<i64>,badges:[String;3],
    thumbnails:Vec<(calls_worker::FrameKey,std::sync::Weak<data::VideoFrame>)>,
}
#[derive(Clone,Debug,PartialEq,Eq)]struct CallButton{id:usize,label:&'static str,enabled:bool}
#[path="calls_ui_data.rs"]mod ui_data;
#[path="calls_devices_ui.rs"]mod devices_ui;
#[path="calls_surface.rs"]mod surface;
use ui_data::button_rects;
struct DeviceJob{stop:Arc<AtomicBool>,rx:mpsc::Receiver<Result<DeviceResult,String>>,thread:std::thread::JoinHandle<()>}
enum DeviceResult{Catalog(Catalog),Test(String)}
struct DeferredConferenceLeave{profile:profiles::Profile,id:i32,last:Instant,attempts:u8}
#[derive(Default)]pub struct State{pub(crate) log:crate::call_history::State,abandoned:BTreeMap<u64,profiles::Profile>,abandoned_leaves:BTreeMap<u64,DeferredConferenceLeave>,call:Option<Active>,retiring:Option<std::thread::JoinHandle<()>>,selection:Selection,window:HWND,ui:CallUi,last:Option<(Retry,String)>,job:Option<DeviceJob>,}
impl State{
    fn remember_conference(&mut self,token:u64,profile:profiles::Profile,id:Option<i32>){if let Some(id)=id{self.abandoned.remove(&token);self.abandoned_leaves.entry(token).or_insert(DeferredConferenceLeave{profile,id,last:Instant::now()-Duration::from_secs(5),attempts:0});}else if self.abandoned.len()<64{self.abandoned.insert(token,profile);}}
    fn retire(&mut self){if let Some(v)=self.call.as_mut(){v.share.take();if let Some(w)=v.worker.take(){self.retiring=Some(w.retire());}if let Target::Peer(p)=&mut v.target{p.signaling.clear();}}}
    fn worker_available(&mut self)->bool{if self.retiring.as_ref().is_some_and(|x|x.is_finished()){if let Some(t)=self.retiring.take(){let _=t.join();}}self.retiring.is_none()}
    fn cancel_job(&mut self){if let Some(j)=self.job.take(){j.stop.store(true,Ordering::Release);self.retiring=Some(j.thread);}}
}
#[link(name="user32")]extern "system"{fn MessageBeep(utype:u32)->i32;}
impl App{
    pub(crate) unsafe fn open_notified_call(&self,id:i32){if !self.call_allowed(){return}let valid=self.calls.borrow().call.as_ref().is_some_and(|a|matches!(&a.target,Target::Peer(p) if p.id==Some(id)&&!p.outgoing)&&a.phase==Phase::Incoming);if valid{self.show_call_window(false);}}
    fn call_allowed(&self)->bool{!self.locked.get()&&!self.banner.session_locked.get()&&self.profile().is_some()&&{let m=self.model.borrow();m.ready&&!m.bot&&!m.stream&&!m.demo}}
    fn call_token(&self,token:u64)->bool{self.calls.borrow().call.as_ref().is_some_and(|v|v.token==token)}
    fn call_name(&self,id:i64)->String{let m=self.model.borrow();m.users.get(&id).cloned().or_else(||m.ids.get(&id).and_then(|i|m.chats.get(*i)).map(|c|c.name.clone())).unwrap_or_else(||format!("Участник {id}"))}
    fn call_timer(&self){unsafe{SetTimer(self.hwnd,timer_ids::CALLS,66,None);self.redraw();let w=self.calls.borrow().window;if !w.is_null(){self.sync_call_controls(w);InvalidateRect(w,null(),0);}}}
    fn call_request(&self,v:&Active,op:&str,mut req:Value)->bool{req["@extra"]=json!({"op":if v.group(){"room_call"}else{"voice_call"},"action":op,"token":v.token,"profile":v.profile.id,"group":if let Target::Room(r)=&v.target{r.id}else{None}});self.send(req)}
    fn room_request(&self,v:&Active,op:&str,mut req:Value,seq:u64)->bool{req["@extra"]=json!({"op":"room_call","action":op,"token":v.token,"profile":v.profile.id,"seq":seq});self.send(req)}
    pub unsafe fn start_voice_call(&self,user:i64){self.start_peer_call(user,false);}
    pub unsafe fn start_video_call(&self,user:i64){self.start_peer_call(user,true);}
    unsafe fn start_peer_call(&self,user:i64,video:bool){
        if !self.call_allowed(){return}let m=self.model.borrow();if user<=0||user==m.me||m.bot_users.contains(&user){return}drop(m);let Some(p)=self.profile()else{return};let mut s=self.calls.borrow_mut();if s.call.is_some()||s.job.is_some()||!s.worker_available(){drop(s);self.alert("Сначала заверши текущий звонок или проверку устройств.");return}let v=Active::new(p,Target::Peer(Peer{user,id:None,outgoing:true,video,signaling:VecDeque::new(),emojis:vec![]}),Phase::Checking);if !self.call_request(&v,"check",json!({"@type":"getUserFullInfo","user_id":user})){drop(s);self.alert("Не удалось проверить доступность звонка.");return}if let Some((mut target,_))=s.last.take(){target.wipe();}s.call=Some(v);drop(s);self.show_call_window(false);self.call_timer();
    }
    pub unsafe fn open_group_call(&self,chat:i64){if !self.call_allowed(){return}let Some(p)=self.profile()else{return};let mut s=self.calls.borrow_mut();if s.call.is_some()||s.job.is_some()||!s.worker_available(){drop(s);self.alert("Сначала заверши текущий звонок или проверку устройств.");return}let v=Active::new(p,Target::Room(Room::new(chat)),Phase::Checking);if !self.call_request(&v,"chat",json!({"@type":"getChat","chat_id":chat})){drop(s);self.alert("Не удалось получить сведения о комнате.");return}if let Some((mut target,_))=s.last.take(){target.wipe();}s.call=Some(v);drop(s);self.show_call_window(false);self.call_timer();}
    pub unsafe fn open_live_story(&self,chat:i64,id:i32,story:i32,protected:bool){
        if !self.story_consent(chat){return}
        if !self.call_allowed()||id<=0||story<=0{return}let Some(profile)=self.profile()else{return};let mut s=self.calls.borrow_mut();if s.call.is_some()||s.job.is_some()||!s.worker_available(){drop(s);self.alert("Сначала заверши текущий звонок.");return}let mut room=Room::new(chat);room.id=Some(id);room.live_story=true;room.story_id=story;room.story_protected=protected;let v=Active::new(profile,Target::Room(room),Phase::Checking);if !self.call_request(&v,"story",json!({"@type":"getStory","story_poster_chat_id":chat,"story_id":story,"only_local":false})){drop(s);self.alert("Не удалось получить прямой эфир.");return}if let Some((mut target,_))=s.last.take(){target.wipe();}s.call=Some(v);drop(s);self.show_call_window(false);self.call_timer();
    }
    pub unsafe fn open_group_call_link(&self,link:&Value)->bool{
        match link["@type"].as_str(){Some("internalLinkTypeGroupCall")=>{if let Some(link)=link["invite_link"].as_str().filter(|s|data::conference_slug(s).is_some()){self.start_conference(Some(json!({"@type":"inputGroupCallLink","link":link})));}else{self.alert("Telegram не вернул действительную ссылку конференции.");}return true},Some("internalLinkTypeVideoChat")=>{},_=>return false}
        if !self.call_allowed(){return true}let Some(username)=link["chat_username"].as_str().filter(|s|!s.is_empty()&&s.len()<=64&&s.bytes().all(|b|b.is_ascii_alphanumeric()||b==b'_'))else{self.alert("Telegram не вернул доступный чат видеозвонка.");return true};let hash=link["invite_hash"].as_str().unwrap_or("");if hash.len()>512||hash.bytes().any(|b|!b.is_ascii_alphanumeric()&&b!=b'-'&&b!=b'_'){self.alert("Некорректная ссылка комнаты.");return true}
        let Some(profile)=self.profile()else{return true};let mut s=self.calls.borrow_mut();if s.call.is_some()||s.job.is_some()||!s.worker_available(){drop(s);self.alert("Сначала заверши текущий звонок.");return true}let mut room=Room::new(0);room.invite_hash=hash.to_owned();room.invite_username=username.to_owned();let v=Active::new(profile,Target::Room(room),Phase::Checking);if !self.call_request(&v,"link_chat",json!({"@type":"searchPublicChat","username":username})){drop(s);self.alert("Не удалось открыть комнату из ссылки.");return true}if let Some((mut target,_))=s.last.take(){target.wipe();}s.call=Some(v);drop(s);self.show_call_window(false);self.call_timer();true
    }
    pub unsafe fn open_conference_message(&self,chat:i64,message:i64){if chat!=0&&message>0{self.start_conference(Some(json!({"@type":"inputGroupCallMessage","chat_id":chat,"message_id":message})));}}
    unsafe fn start_conference(&self,input:Option<Value>){
        if !self.call_allowed(){return}let Some(profile)=self.profile()else{return};let me=self.model.borrow().me;if me<=0{return}
        {let mut s=self.calls.borrow_mut();if !s.abandoned.is_empty()||!s.abandoned_leaves.is_empty(){drop(s);self.alert("Предыдущая конференция ещё завершает выход. Если Telegram не отвечает, переподключи профиль.");return}if s.call.is_some()||s.job.is_some()||!s.worker_available(){drop(s);self.alert("Сначала заверши текущий звонок.");return}}
        // The pre-join participants result is an ordinary read-only preview,
        // never the cryptographic roster. Only after explicit user approval do
        // we allocate devices or send createGroupCall/joinGroupCall.
        if input.is_none()&&!self.call_approve("Создать E2E-конференцию?","Отдельная зашифрованная конференция Telegram. Чат или канал не создаётся. Микрофон и камера будут выключены, пока ты сам их не включишь. Сверяй код из четырёх эмодзи вместе с участниками.","Создать"){return}
        if !self.call_allowed()||self.profile().as_ref()!=Some(&profile)||self.model.borrow().me!=me{return}
        let preview=input.clone();let mut s=self.calls.borrow_mut();if s.call.is_some()||s.job.is_some()||!s.abandoned.is_empty()||!s.abandoned_leaves.is_empty()||!s.worker_available(){return}let mut room=Room::new(0);room.identity=json!({"@type":"messageSenderUser","user_id":me});room.conference=Some(Conference::new(input,me));let v=Active::new(profile,Target::Room(room),Phase::Checking);let token=v.token;if let Some((mut target,_))=s.last.take(){target.wipe();}s.call=Some(v);drop(s);
        self.show_call_window(false);if let Some(mut input)=preview{let sent={let s=self.calls.borrow();s.call.as_ref().is_some_and(|a|self.call_request(a,"conference_preview",json!({"@type":"getGroupCallParticipants","input_group_call":input,"limit":100})))};config::clear_value(&mut input);if !sent{self.call_fail("Не удалось запросить список участников конференции.");}else{self.call_timer();}}else if !self.call_prepare(token){self.call_fail("Не удалось подготовить зашифрованную конференцию.");}
    }
    fn call_prepare(&self,token:u64)->bool{if !self.call_allowed(){return false}let Some(p)=self.profile()else{return false};let mut s=self.calls.borrow_mut();if !s.worker_available(){return false}let Some(v)=s.call.as_mut().filter(|v|v.token==token&&v.current(&p))else{return false};if !matches!(v.phase,Phase::Incoming|Phase::Checking){return false}let (id,mode)=match &v.target{Target::Peer(p)=>(p.user,Mode::Private{outgoing:p.outgoing,video:p.video}),Target::Room(r)=>if r.conference.is_some(){(v.token as i64,Mode::Conference)}else{(i64::from(r.id.unwrap_or(0)),Mode::Group)}};if id==0{return false}let Some(w)=Worker::spawn(id,mode)else{return false};v.worker=Some(w);v.phase(Phase::Preparing);drop(s);self.call_timer();true}
    unsafe fn call_approve(&self,title:&str,detail:&str,button:&str)->bool{let window=self.calls.borrow().window;let owner=if window.is_null(){self.hwnd}else{window};let old=self.busy.replace(true);let accepted=modal::confirm(owner,title,detail,button);self.busy.set(old||self.locked.get());accepted&&!self.locked.get()}
    unsafe fn popup_call(&self,items:&[(usize,String)])->usize{
        let old=self.busy.replace(true);
        let call=self.calls.borrow().window;
        let owner=if call.is_null(){self.hwnd}else{call};
        let area=client(owner);
        let dpi=GetDpiForWindow(owner).max(96) as i32;
        let left=((area.right-scale(320,dpi))/2).max(scale(16,dpi));
        let top=((area.bottom-scale(320,dpi))/3).max(scale(16,dpi));
        let n=popup::show(owner,items,left,top);
        self.busy.set(old||self.locked.get());
        if self.locked.get(){0}else{n}
    }
    unsafe fn choose_devices(&self,c:&Catalog,initial:&Selection,video:bool,group:bool,receive_only:bool)->Option<Selection>{let mut selection=c.select(initial);if receive_only{selection.camera=None;}if c.speakers.is_empty()||(!group&&c.microphones.is_empty()){self.alert("Не найдены необходимые медиаустройства Windows.");return None}loop{let name=|x:&Option<calls_worker::DeviceInfo>|x.as_ref().map(|d|d.name.as_str()).unwrap_or("Не выбрано").to_owned();let items=vec![(1,format!("Микрофон · {}",name(&selection.microphone))),(2,format!("Динамики · {}",name(&selection.speaker))),(3,format!("Камера · {}",name(&selection.camera))),(4,if receive_only&&selection.camera.is_none(){"Принять без камеры".into()}else{"Продолжить с этими устройствами".into()})];match self.popup_call(&items){0=>return None,4=>{if c.contains(&selection,video,group){return Some(selection)}self.alert("Выбери необходимые устройства.");},id@1..=3=>{let (rows,field)=match id{1=>(&c.microphones,&mut selection.microphone),2=>(&c.speakers,&mut selection.speaker),_=>(&c.cameras,&mut selection.camera)};let mut options=rows.iter().enumerate().map(|(i,d)|(3000+i,format!("{} {}",if field.as_ref().is_some_and(|a|a.meta==d.meta){"✓"}else{""},d.name))).collect::<Vec<_>>();if id==3||id==1&&group{options.push((9,"Не использовать".into()));}let n=self.popup_call(&options);if n==9{*field=None;}else if let Some(d)=n.checked_sub(3000).and_then(|i|rows.get(i)){*field=Some(d.clone());}},_=>{}}}}
    pub unsafe fn call_devices(&self){
        if !self.call_allowed(){return}
        let current=self.calls.borrow().call.as_ref().map(|a|(a.token,a.phase));
        if let Some((token,phase))=current{
            self.show_call_window(false);
            if self.call_token(token){
                if phase==Phase::Connected{self.runtime_devices();self.call_timer();}
                else{self.alert("Выбор устройств доступен во время разговора и до начала звонка.");}
            }
            return
        }
        self.hide_call_window();
        let mut s=self.calls.borrow_mut();
        if s.call.is_some()||s.job.is_some()||!s.worker_available(){
            drop(s);self.alert("Дождись завершения предыдущей операции с устройствами.");return
        }
        let stop=Arc::new(AtomicBool::new(false));
        let (tx,rx)=mpsc::channel();
        let thread=std::thread::spawn(move||{let _=tx.send(calls_worker::catalog().map(DeviceResult::Catalog).map_err(str::to_owned));});
        s.job=Some(DeviceJob{stop,rx,thread});
        drop(s);self.call_timer();
    }
    unsafe fn share_toggle(&self){
        if !self.call_allowed(){return}
        let (token,already,can)={let s=self.calls.borrow();let Some(a)=s.call.as_ref()else{return};(a.token,a.share.is_some(),a.share_allowed())};
        if already{let mut s=self.calls.borrow_mut();if let Some(a)=s.call.as_mut(){Self::request_share_stop(a);}return}
        if !can{self.alert("В этом звонке нельзя передавать экран.");return}
        let rows=calls_worker::screen::catalog();if rows.is_empty(){self.alert("Нет доступных источников Windows.");return}
        let items=rows.iter().enumerate().map(|(i,r)|(3000+i,r.label())).collect::<Vec<_>>();let choice=self.popup_call(&items);let Some(source)=choice.checked_sub(3000).and_then(|i|rows.get(i)).cloned()else{return};
        if !self.call_token(token)||!self.call_allowed()||!source.valid(){return}
        if !self.call_approve("Начать демонстрацию?",&format!("{} станет виден участникам этого вызова. Передаются только кадры выбранного источника, без звука системы. В личном звонке камера выключится. Остановить можно кнопкой «Остановить показ».",source.label()),"Показать экран"){return}
        if !self.call_token(token)||!self.call_allowed()||!source.valid(){return}
        let guard=if source.monitor(){match calls_worker::screen::PrivacyGuard::new(){Ok(g)=>Some(g),Err(_)=>{self.alert("Windows не подтвердила исключение окон Hadal из захвата.");return}}}else{None};
        let serial=NEXT.fetch_add(1,Ordering::Relaxed);let mut s=self.calls.borrow_mut();let Some(a)=s.call.as_mut().filter(|a|a.token==token&&a.share_allowed()&&a.share.is_none())else{return};let share=ScreenShare::new(serial,guard);
        if a.worker.as_ref().is_some_and(|w|w.send(Command::ShareStart(serial,source,share.stop.clone()))){a.share=Some(share);a.note="Подключаю демонстрацию…".into();}else{a.note="Не удалось запросить демонстрацию.".into();}
    }
    fn request_share_stop(a:&mut Active){if let Some(s)=a.share.as_mut(){if !s.stopping{s.stopping=true;s.active=false;s.since=Instant::now();s.stop.store(true,Ordering::Release);if let Some(w)=&a.worker{let _=w.send(Command::ShareStop(s.serial));}}}}
    fn share_end_request(&self,a:&mut Active)->bool{
        let Some(s)=a.share.as_ref()else{return true};if !s.stopping||!s.td_joined||s.td_pending||s.td_ending{return true}
        let serial=s.serial;let Target::Room(r)=&a.target else{return false};let Some(id)=r.id else{return false};
        if !self.room_request(a,"share_end",json!({"@type":"endGroupCallScreenSharing","group_call_id":id}),serial){return false}
        let s=a.share.as_mut().unwrap();s.td_ending=true;s.since=Instant::now();true
    }
    unsafe fn share_result(&self,v:&Value,token:u64,profile:&profiles::Profile,op:&str)->bool{
        let serial=v["@extra"]["seq"].as_u64().unwrap_or(0);let ty=v["@type"].as_str().unwrap_or("");let mut s=self.calls.borrow_mut();let Some(a)=s.call.as_mut().filter(|a|a.token==token&&a.current(profile)&&a.phase!=Phase::Ending)else{return true};let Some(tx)=a.share.as_mut().filter(|x|x.serial==serial)else{return true};
        if op=="share_start"&&tx.td_pending{tx.td_pending=false;
            if ty=="text"{tx.td_joined=true;let valid=v["text"].as_str().filter(|x|!x.is_empty()&&x.len()<=1024*1024&&serde_json::from_str::<Value>(x).is_ok_and(|j|j["transport"].is_object()&&j["stream"].is_null()&&j["rtmp"].is_null()));
                if !tx.stopping{if let Some(payload)=valid{if a.worker.as_ref().is_none_or(|w|!w.send(Command::ShareConnect(serial,payload.to_owned()))){Self::request_share_stop(a);}}else{Self::request_share_stop(a);}}
            }else{Self::request_share_stop(a);a.note="Telegram не разрешил демонстрацию.".into();}
        }else if op=="share_end"&&tx.td_ending{if ty=="ok"||ty=="error"&&v["message"].as_str().is_some_and(|m|matches!(m,"GROUPCALL_JOIN_MISSING"|"GROUPCALL_INVALID"|"GROUPCALL_FORBIDDEN"|"GROUPCALL_VIDEO_STOPPED")){tx.td_ending=false;tx.td_joined=false;}else{drop(s);self.call_fail("Telegram не подтвердил остановку демонстрации; звонок завершён.");return true}}
        if !self.share_end_request(a){drop(s);self.call_fail("Не удалось остановить демонстрацию в Telegram; звонок завершён.");return true}
        if a.share.as_ref().is_some_and(ScreenShare::finished){a.share.take();}drop(s);self.call_timer();true
    }
    unsafe fn device_menu(&self,c:Catalog){if !self.call_allowed(){return}let initial=self.calls.borrow().selection.clone();let Some(s)=self.choose_devices(&c,&initial,false,true,false)else{return};self.calls.borrow_mut().selection=s.clone();let items=vec![(1,"Проверить микрофон локально (2 секунды)".into()),(2,"Воспроизвести системный звук".into()),(3,"Готово".into())];let n=self.popup_call(&items);let mic=n==1;let dev=if n==1{s.microphone}else if n==2{s.speaker}else{return};let Some(dev)=dev else{self.alert("Не выбрано устройство.");return};if !self.call_approve("Локальная проверка устройства",if mic{"Микрофон включится только на 2 секунды. Скажи несколько слов. Запись не сохраняется и никуда не отправляется."}else{"На выбранный выход будет передан существующий системный звук Windows. Никакого звонка не будет."},"Проверить"){return}if !self.call_allowed(){return}let stop=Arc::new(AtomicBool::new(false));let flag=stop.clone();let (tx,rx)=mpsc::channel();let thread=std::thread::spawn(move||{let _=tx.send(crate::call_devices::test(dev,mic,flag).map(DeviceResult::Test));});self.calls.borrow_mut().job=Some(DeviceJob{stop,rx,thread});self.call_timer();}
    fn live_story_close(&self,a:&mut Active){if let Target::Room(r)=&mut a.target{if r.story_open{r.story_open=false;self.send(json!({"@type":"closeStory","story_poster_chat_id":r.chat,"story_id":r.story_id,"@extra":{"op":"story_closed"}}));}}}
    unsafe fn protect_call_window(&self,h:HWND,protected:bool)->bool{if !protected{return true}if h.is_null()||SetWindowDisplayAffinity(h,WDA_EXCLUDEFROMCAPTURE)==0{return false}let mut affinity=0u32;GetWindowDisplayAffinity(h,&mut affinity)!=0&&affinity==WDA_EXCLUDEFROMCAPTURE}
    fn discard_req(v:&Active,disconnected:bool)->Option<Value>{match &v.target{Target::Peer(p)=>Some(json!({"@type":"discardCall","call_id":p.id?,"is_disconnected":disconnected,"invite_link":"","duration":v.connected.map_or(0,|t|t.elapsed().as_secs().min(i32::MAX as u64)as i32),"is_video":p.video,"connection_id":"0"})),Target::Room(r) if v.request_sent=>Some(json!({"@type":"leaveGroupCall","group_call_id":r.id?})),_=>None}}
    pub fn call_end(&self,disconnected:bool){let mut s=self.calls.borrow_mut();let Some(v)=s.call.as_mut()else{return};self.live_story_close(v);let wait=matches!(&v.target,Target::Peer(p) if p.id.is_none()&&p.outgoing)&&v.request_sent||matches!(&v.target,Target::Room(r) if r.join_pending);let req=if wait{None}else{Self::discard_req(v,disconnected)};s.retire();let sent=req.is_some_and(|r|s.call.as_ref().is_some_and(|v|v.end_sent||self.call_request(v,"discard",r)));if sent||wait{if let Some(v)=s.call.as_mut(){v.end_sent=sent;v.phase(Phase::Ending);}}else{let deferred=s.call.as_ref().and_then(|a|match &a.target{Target::Room(r) if r.conference.is_some()&&a.request_sent=>Some((a.token,a.profile.clone(),r.id)),_=>None});if let Some((token,profile,id))=deferred{s.remember_conference(token,profile,id);}s.call=None;}drop(s);self.call_timer();}
    pub fn call_stop(&self){let mut s=self.calls.borrow_mut();if let Some((mut target,_))=s.last.take(){target.wipe();}s.cancel_job();if let Some(a)=s.call.as_mut(){a.retry_allowed=false;}let incoming=s.call.as_ref().is_some_and(|v|v.phase==Phase::Incoming);if incoming{s.call=None;}drop(s);if !incoming{self.call_end(true);}unsafe{self.hide_call_window();}}
    pub fn call_reset_profile(&self){self.call_log_reset();self.call_stop();let mut s=self.calls.borrow_mut();s.retire();s.call=None;if let Some((mut target,_))=s.last.take(){target.wipe();}s.selection=Selection::default();s.abandoned.clear();s.abandoned_leaves.clear();}
    pub fn call_join_retired(&self){let mut s=self.calls.borrow_mut();s.cancel_job();if let Some(t)=s.retiring.take(){let _=t.join();}}
    unsafe fn call_fail(&self,msg:&str){let target=self.calls.borrow().call.as_ref().filter(|a|a.retry_allowed).map(Active::retry);if let Some(t)=target{self.calls.borrow_mut().last=Some((t,msg.to_owned()));}self.call_end(true);if !self.locked.get(){self.show_call_window(false);}self.call_timer();}
    fn call_done(&self,why:&str){let mut s=self.calls.borrow_mut();let last=s.call.as_ref().filter(|a|a.retry_allowed).map(|v|(v.retry(),why.to_owned()));let abandoned=s.call.as_ref().and_then(|a|match &a.target{Target::Room(r) if r.conference.is_some()&&r.join_pending=>Some((a.token,a.profile.clone(),r.id)),_=>None});if let Some((token,profile,id))=abandoned{s.remember_conference(token,profile,id);}if let Some(v)=s.call.as_mut(){self.live_story_close(v);}s.retire();s.call=None;if s.last.is_none()&&!self.locked.get()&&!self.model.borrow().stream{s.last=last;}else if let Some((mut t,_))=last{t.wipe();}drop(s);self.call_timer();}
    unsafe fn peer_event(&self,v:&Value)->bool{
        let ty=v["@type"].as_str().unwrap_or("");let ex=&v["@extra"];
        if ty=="updateNewCallSignalingData"{let id=data::call_id(&v["call_id"]);let mut s=self.calls.borrow_mut();let Some(a)=s.call.as_mut()else{return true};let Target::Peer(p)=&mut a.target else{return true};if p.id.is_none()||p.id!=id||a.worker.is_none(){return true}let Some(sig)=v["data"].as_str().and_then(|d|data::b64_decode(d,65536)).filter(|d|!d.is_empty())else{drop(s);self.call_fail("Некорректный сигнал звонка.");return true};if matches!(a.phase,Phase::Connecting|Phase::Connected){if !a.worker.as_ref().unwrap().send(Command::Signal(sig)){drop(s);self.call_fail("Очередь сигналов переполнена.");}}else if p.signaling.len()<64&&p.signaling.iter().map(Vec::len).sum::<usize>()+sig.len()<=512*1024{p.signaling.push_back(sig);}else{drop(s);self.call_fail("Очередь сигналов переполнена.");}return true;}
        if ty=="updateCall"{
            let c=&v["call"];let Some(id)=data::call_id(&c["id"])else{return true};let Some(user)=data::id(&c["user_id"]).filter(|n|*n>0)else{return true};let state=c["state"]["@type"].as_str().unwrap_or("");let Some(profile)=self.profile()else{return true};let outgoing=c["is_outgoing"]==true;let video=c["is_video"]==true;
            if state!="callStatePending"{self.notice_forget_call(id);}
            if state=="callStatePending"&&!outgoing&&!self.call_allowed()&&(self.locked.get()||self.model.try_borrow().is_ok_and(|m|m.stream)){let f=FLASHWINFO{cbSize:std::mem::size_of::<FLASHWINFO>()as u32,hwnd:self.hwnd,dwFlags:FLASHW_TRAY,uCount:2,dwTimeout:0};FlashWindowEx(&f);return true;}
            if self.calls.borrow().call.is_none()&&state=="callStatePending"&&!outgoing&&self.call_allowed(){let mut s=self.calls.borrow_mut();if s.job.is_some()||!s.worker_available(){return true}if let Some((mut target,_))=s.last.take(){target.wipe();}s.call=Some(Active::new(profile.clone(),Target::Peer(Peer{user,id:Some(id),outgoing:false,video,signaling:VecDeque::new(),emojis:vec![]}),Phase::Incoming));drop(s);let f=FLASHWINFO{cbSize:std::mem::size_of::<FLASHWINFO>()as u32,hwnd:self.hwnd,dwFlags:FLASHW_TRAY,uCount:4,dwTimeout:0};FlashWindowEx(&f);self.show_call_window(true);self.call_timer();return true;}
            let mut s=self.calls.borrow_mut();let Some(a)=s.call.as_mut().filter(|v|v.current(&profile))else{return true};let Target::Peer(p)=&mut a.target else{return true};if p.user!=user||p.outgoing!=outgoing||p.id.is_some_and(|i|i!=id)||outgoing&&!a.request_sent{return true}p.id=Some(id);if a.phase==Phase::Ending{if matches!(state,"callStateDiscarded"|"callStateError"){drop(s);self.call_done("Звонок завершён.");return true}if !a.end_sent{let r=Self::discard_req(a,true).unwrap();a.end_sent=self.call_request(a,"discard",r);}return true}
            match state{
                "callStateExchangingKeys" if a.worker.is_some()=>a.phase(Phase::Exchanging),
                "callStateReady" if a.worker.is_some()&&a.request_sent&&!matches!(a.phase,Phase::Connecting|Phase::Connected)=>{if self.locked.get(){drop(s);self.call_stop();return true}let Some(ready)=data::Ready::parse(&c["state"])else{drop(s);self.call_fail("Несовместимые параметры звонка Telegram.");return true};p.emojis=ready.emojis.clone();let worker=a.worker.as_ref().unwrap();if !worker.send(Command::Connect(ready)){drop(s);self.call_fail("Не удалось запустить медиасеанс.");return true}while let Some(sig)=p.signaling.pop_front(){if !worker.send(Command::Signal(sig)){drop(s);self.call_fail("Очередь сигналов переполнена.");return true}}a.phase(Phase::Connecting);},
                "callStateReady" if a.worker.is_none()=>{drop(s);self.call_done("Звонок был принят на другом устройстве.");return true},
                "callStateHangingUp"|"callStateDiscarded"|"callStateError"=>{drop(s);self.call_done(if state=="callStateError"{"Telegram завершил звонок с ошибкой."}else{"Звонок завершён."});return true},_=>{}
            }drop(s);self.call_timer();return true;
        }
        if ex["op"]!="voice_call"{return false}let Some(p)=self.profile()else{return true};let token=ex["token"].as_u64().unwrap_or(0);let Some((user,video,phase))=self.calls.borrow().call.as_ref().filter(|a|a.token==token&&a.current(&p)).and_then(|a|if let Target::Peer(p)=&a.target{Some((p.user,p.video,a.phase))}else{None})else{return true};let op=ex["action"].as_str().unwrap_or("");
        if op=="check"{if phase!=Phase::Checking||!self.call_allowed()||ty!="userFullInfo"||v["can_be_called"]!=true||(video&&v["supports_video_calls"]!=true){self.call_fail("Telegram сейчас не разрешает этот вызов.");return true}let name=self.call_name(user);if self.call_approve(if video{"Видеозвонок"}else{"Голосовой звонок"},&format!("Позвонить: {name}?\nПосле ответа будут включены выбранные устройства. {}",if video{"Камера включится только после принятия."}else{"Камера не включается автоматически."}),"Позвонить")&&self.call_prepare(token){if self.contact_is_open(){self.contact_close();}}else if self.call_token(token){self.call_end(false);}return true}
        if op=="discard"&&matches!(ty,"ok"|"error"){self.call_done(if ty=="ok"{"Звонок завершён."}else{"Медиасеанс остановлен; сервер не подтвердил завершение."});return true}if ty=="error"{self.call_fail("Telegram не подтвердил звонок или сигнал.");return true}
        if op=="create"&&ty=="callId"{let Some(id)=data::call_id(&v["id"])else{self.call_fail("Telegram не вернул ID звонка.");return true};let mut s=self.calls.borrow_mut();let Some(a)=s.call.as_mut()else{return true};let Target::Peer(p)=&mut a.target else{return true};if p.id.is_some_and(|old|old!=id){drop(s);self.call_fail("Несовпадение ID звонка.");return true}p.id=Some(id);if a.phase==Phase::Ending&&!a.end_sent{let req=Self::discard_req(a,true).unwrap();a.end_sent=self.call_request(a,"discard",req);}}
        true
    }
    pub unsafe fn call_event(&self,v:&Value)->bool{
        let ty=v["@type"].as_str().unwrap_or("");if matches!(ty,"updateStory"|"updateStoryDeleted"){
            let raw=if ty=="updateStory"{&v["story"]}else{v};let chat=data::id(if ty=="updateStory"{&raw["poster_chat_id"]}else{&raw["story_poster_chat_id"]});let id=data::id(if ty=="updateStory"{&raw["id"]}else{&raw["story_id"]});let mut s=self.calls.borrow_mut();let h=s.window;let mut ended=false;let mut protect=false;if let Some(a)=s.call.as_mut(){if let Target::Room(r)=&mut a.target{if r.live_story&&chat==Some(r.chat)&&id==Some(i64::from(r.story_id)){ended=ty=="updateStoryDeleted"||raw["content"]["@type"]!="storyContentLive"||data::call_id(&raw["content"]["group_call_id"])!=r.id;if !ended&&raw["can_be_forwarded"]!=true{r.story_protected=true;protect=true;}}}}drop(s);if ended{self.call_fail("Прямой эфир завершён или изменился.");}else if protect&&!self.protect_call_window(h,true){self.hide_call_window();self.call_end(true);self.alert("Windows не смогла защитить окно этого прямого эфира.");}
        }
        if ty=="updateChatActiveStories"{let raw=&v["active_stories"];let ended={let st=self.calls.borrow();st.call.as_ref().is_some_and(|a|matches!(&a.target,Target::Room(r) if r.live_story&&data::id(&raw["chat_id"])==Some(r.chat)&&!raw["stories"].as_array().into_iter().flatten().any(|s|data::id(&s["story_id"])==Some(i64::from(r.story_id))&&s["is_live"]==true)))};if ended{self.call_fail("Прямой эфир больше не находится среди активных историй.");}}
        if v["@extra"]["op"]=="room_story_open"&&ty=="error"{let mut s=self.calls.borrow_mut();if let Some(a)=s.call.as_mut(){if let Target::Room(r)=&mut a.target{if r.live_story{r.story_open=false;a.note="Telegram не подтвердил открытие истории.".into();}}}return true}
        self.peer_event(v)||self.room_event(v)
    }
    unsafe fn room_event(&self,v:&Value)->bool{
        let ty=v["@type"].as_str().unwrap_or("");let ex=&v["@extra"];
        if matches!(ty,"updateGroupCall"|"updateGroupCallParticipant"|"updateGroupCallParticipants"|"updateGroupCallVerificationState"){
            let id=if ty=="updateGroupCall"{data::call_id(&v["group_call"]["id"])}else{data::call_id(&v["group_call_id"])};let mut s=self.calls.borrow_mut();if ty=="updateGroupCall"&&v["group_call"]["is_active"]==false{if let Some(id)=id{s.abandoned_leaves.retain(|_,x|x.id!=id);}}let Some(a)=s.call.as_mut()else{return true};let Target::Room(r)=&mut a.target else{return true};if r.id.is_none()||r.id!=id{if r.id.is_none()&&r.join_pending{if let (Some(c),Some(id))=(&mut r.conference,id){if c.early.len()<2048{c.early.push_back((id,v.clone()));}}}return true}
            if ty=="updateGroupCallParticipants"{if let Some(c)=&mut r.conference{let Some(members)=data::conference_members(&v["participant_user_ids"])else{c.members.clear();if let Some(w)=&a.worker{w.conference_roster(BTreeSet::new());}drop(s);self.call_fail("Некорректный список E2E-участников Telegram.");return true};let changed=c.members!=members;c.members=members;if changed{if let Some(w)=&a.worker{w.conference_roster(c.members.clone());}r.sources_dirty=true;}if c.members.contains(&c.me){c.seen_self=true;if c.media_connected&&c.verified_info&&a.phase==Phase::Connecting{a.note.clear();a.connected=Some(Instant::now());a.phase(Phase::Connected);}}else if c.verified_info&&c.seen_self{drop(s);self.call_fail("Telegram исключил этот профиль из списка участников защищённой конференции.");return true}}drop(s);self.call_timer();return true}
            if ty=="updateGroupCallVerificationState"{if let Some(c)=&mut r.conference{if let Some(g)=data::id(&v["generation"]).and_then(|x|i32::try_from(x).ok()).filter(|g|*g>=c.generation){c.generation=g;c.emojis=data::conference_emojis(&v["emojis"]).unwrap_or_default();}}drop(s);self.call_timer();return true}
            if ty=="updateGroupCall"{if r.conference.is_some(){let raw=&v["group_call"];if raw["is_video_chat"]!=false||raw["is_live_story"]!=false||raw["is_rtmp_stream"]!=false{drop(s);self.call_fail("Telegram сообщил неожиданный тип E2E-конференции. Небезопасный транспорт запрещён.");return true}if let Some(c)=&mut r.conference{if let Some(link)=raw["invite_link"].as_str().and_then(data::conference_slug){c.invite=format!("https://t.me/call/{link}");}}}r.info=room_info(&v["group_call"]);if r.info["is_active"]!=true||(a.request_sent&&r.info["need_rejoin"]==true){drop(s);self.call_fail("Видеочат завершился или соединение потеряно. Можно войти повторно.");return true}if a.phase==Phase::Connected&&r.info["is_joined"]==false{drop(s);self.call_done("Telegram сообщил о выходе из комнаты.");return true}if a.camera&&(r.info["can_enable_video"]!=true||r.info["is_my_video_enabled"]==false&&r.camera_pending!=Some(true)){a.camera=false;if let Some(w)=&a.worker{let _=w.send(Command::Camera(false));}}}
            else{let p=&v["participant"];let Some(owner)=data::sender(&p["participant_id"])else{return true};if p["order"].as_str()==Some(""){r.participants.remove(&owner);}else if r.participants.len()<512||r.participants.contains_key(&owner){r.participants.insert(owner,p.clone());}if p["is_current_user"]==true{if let Some(tx)=a.share.as_mut(){if p["screen_sharing_video_info"].is_object(){tx.seen_participant=true;}else if tx.seen_participant&&!tx.stopping{tx.stopping=true;tx.active=false;tx.since=Instant::now();tx.stop.store(true,Ordering::Release);if let Some(w)=&a.worker{let _=w.send(Command::ShareStop(tx.serial));}}}}if p["is_current_user"]==true&&p["is_muted_for_all_users"]==true&&!a.muted{a.muted=true;if let Some(w)=&a.worker{let _=w.send(Command::Mute(true));}}r.sources_dirty=true;}
            drop(s);self.call_timer();return true;
        }
        if ex["op"]!="room_call"{return false}let Some(profile)=self.profile()else{return true};let token=ex["token"].as_u64().unwrap_or(0);let op=ex["action"].as_str().unwrap_or("");if !self.call_token(token){
            // Cancelled while Telegram was allocating the join ID: consume exactly
            // this profile/token's late result. No media worker, key or fallback.
            let mut s=self.calls.borrow_mut();if ex["profile"].as_str()!=Some(profile.id.as_str()){return true}
            if matches!(op,"conference_create"|"conference_join")&&matches!(ty,"groupCallInfo"|"error"){if s.abandoned.get(&token)==Some(&profile){s.abandoned.remove(&token);if ty=="groupCallInfo"{if let Some(id)=data::call_id(&v["group_call_id"]){s.remember_conference(token,profile.clone(),Some(id));}}}}
            if op=="discard"&&matches!(ty,"ok"|"error"){let same=s.abandoned_leaves.get(&token).is_some_and(|x|x.profile==profile&&data::call_id(&ex["group"])==Some(x.id));if same&&(ty=="ok"||v["message"].as_str().is_some_and(|m|matches!(m,"GROUPCALL_JOIN_MISSING"|"GROUPCALL_INVALID"|"GROUPCALL_FORBIDDEN"))){s.abandoned_leaves.remove(&token);}}
            drop(s);self.call_timer();return true}
        if matches!(op,"share_start"|"share_end"){return self.share_result(v,token,&profile,op)}
        // Segment replies may fail normally when a live stream is catching up.
        if op=="segment"||op=="timestamp"{let mut s=self.calls.borrow_mut();let Some(a)=s.call.as_mut()else{return true};let Target::Room(r)=&mut a.target else{return true};let Some(w)=a.worker.as_ref()else{return true};if op=="timestamp"{r.timestamp_pending=false;if ty=="groupCallStreams"{let stamp=v["streams"].as_array().into_iter().flatten().filter_map(|v|data::id(&v["time_offset"])).filter(|n|*n>0).max().unwrap_or(0);if stamp>0{let _=w.send(Command::Timestamp(stamp));}}}else if let Some((seg,_))=ex["seq"].as_u64().and_then(|n|r.segments.remove(&n)){let b=if ty=="data"{v["data"].as_str().and_then(|x|data::b64_decode(x,16*1024*1024))}else{None};let (status,b)=if let Some(b)=b{(3,b)}else if v["code"]==429||(v["message"].as_str().unwrap_or("").contains("TOO_OLD")){(1,vec![])}else{(0,vec![])};let _=w.send(Command::Segment(seg,status,b));}return true}
        if matches!(op,"join"|"conference_join"|"conference_create")&&ty=="error"{if let Some(a)=self.calls.borrow_mut().call.as_mut(){if let Target::Room(r)=&mut a.target{r.join_pending=false;}}self.call_done("Telegram не подтвердил вход в комнату.");return true}
        if op=="conference_end"&&ty=="error"{self.call_end(true);return true}
        if matches!(op,"discard"|"conference_end")&&matches!(ty,"ok"|"error"){if ty=="error"{let mut s=self.calls.borrow_mut();let deferred=s.call.as_ref().and_then(|a|match &a.target{Target::Room(r) if r.conference.is_some()=>r.id.map(|id|(a.token,a.profile.clone(),id)),_=>None});if let Some((token,p,id))=deferred{s.remember_conference(token,p,Some(id));}}self.call_done(if ty=="ok"{"Выход из комнаты подтверждён."}else{"Медиа остановлено; Telegram не подтвердил выход."});return true}
        if ty=="error"{if matches!(op,"mute"|"camera"|"participants"){let mut s=self.calls.borrow_mut();if let Some(a)=s.call.as_mut(){if let Target::Room(r)=&mut a.target{if op=="mute"{r.mute_pending=None;}if op=="camera"{r.camera_pending=None;}}}drop(s);self.alert("Telegram не подтвердил изменение. Проверь права комнаты.");return true}self.call_fail("Telegram отклонил запрос видеочата.");return true}
        let mut s=self.calls.borrow_mut();let Some(a)=s.call.as_mut().filter(|v|v.current(&profile))else{return true};let Target::Room(r)=&mut a.target else{return true};
        match(op,ty){
            ("conference_preview","groupCallParticipants")=>{if a.phase!=Phase::Checking||r.conference.as_ref().is_none_or(|c|c.input.is_none()){return true}let Some(total)=data::id(&v["total_count"]).filter(|n|*n>=0)else{drop(s);self.call_fail("Некорректный предварительный список участников.");return true};let Some(rows)=v["participant_ids"].as_array().filter(|a|a.len()<=100)else{drop(s);self.call_fail("Не удалось получить предварительный список участников.");return true};let names=rows.iter().take(10).map(|p|if let Some(id)=data::sender(p).filter(|n|*n>0){self.call_name(id)}else{"Неизвестный участник".into()}).collect::<Vec<_>>();let additional=total.saturating_sub(names.len() as i64);let detail=format!("Сейчас участников: {total}.{}{}\n\nЭто предварительный список; участники могут измениться. Сверь код из четырёх эмодзи после входа. Микрофон и камера будут выключены до твоего действия.",if names.is_empty(){String::new()}else{format!("\n{}",names.join(", "))},if additional>0{format!("\nЕщё {additional}")}else{String::new()});drop(s);
                if self.call_approve("Войти в E2E-конференцию?",&detail,"Войти")&&self.call_token(token){if !self.call_prepare(token){self.call_fail("Не удалось подготовить E2E-конференцию.");}}else if self.call_token(token){self.call_end(false);}return true},
            ("conference_join"|"conference_create","groupCallInfo")=>{if r.conference.is_none(){return true}r.join_pending=false;let Some(id)=data::call_id(&v["group_call_id"])else{drop(s);self.call_fail("Telegram не вернул идентификатор конференции.");return true};r.id=Some(id);
                if a.phase==Phase::Ending{a.end_sent=self.call_request(a,"discard",json!({"@type":"leaveGroupCall","group_call_id":id}));return true}if a.phase!=Phase::Joining{return true}
                let Some(payload)=v["join_payload"].as_str().filter(|x|!x.is_empty()&&x.len()<=1024*1024&&serde_json::from_str::<Value>(x).is_ok_and(|j|j.is_object()))else{drop(s);self.call_fail("Некорректные данные RTC-входа в E2E-конференцию.");return true};
                let c=r.conference.as_mut().unwrap();c.join_payload=payload.to_owned();let mut early=std::mem::take(&mut c.early);if !self.call_request(a,"conference_info",json!({"@type":"getGroupCall","group_call_id":id})){drop(s);self.call_fail("Не удалось проверить тип E2E-конференции.");return true}drop(s);
                while let Some((group,mut update))=early.pop_front(){if group==id&&self.call_token(token){self.room_event(&update);}config::clear_value(&mut update);}self.call_timer();return true;},
            ("conference_info","groupCall")=>{let Some(c)=r.conference.as_mut()else{return true};let Some(id)=r.id else{return true};if a.phase==Phase::Ending{return true}if a.phase!=Phase::Joining||data::call_id(&v["id"])!=Some(id)||v["is_active"]!=true||v["is_joined"]!=true||v["is_video_chat"]!=false||v["is_live_story"]!=false||v["is_rtmp_stream"]!=false||v["need_rejoin"]==true{drop(s);self.call_fail("Не подтверждён отдельный зашифрованный сеанс Telegram.");return true}
                let Some(lease)=self.session.borrow().as_ref().filter(|s|s.profile==profile).and_then(|s|s.crypto_mailbox().for_call(id))else{drop(s);self.call_fail("TDLib не открыл контекст шифрования конференции.");return true};
                c.verified_info=true;if let Some(link)=v["invite_link"].as_str().and_then(data::conference_slug){c.invite=format!("https://t.me/call/{link}");}r.info=room_info(v);let payload=std::mem::take(&mut c.join_payload);let bound=if let Some(w)=&a.worker{w.bind_conference(lease,c.me,c.members.clone())&&w.send(Command::GroupConnect(payload))}else{lease.cancel();false};if !bound{drop(s);self.call_fail("Не удалось связать нативный RTC с шифрованием TDLib.");return true}a.phase(Phase::Connecting);self.call_request(a,"participants",json!({"@type":"loadGroupCallParticipants","group_call_id":id,"limit":100}));},
            ("chat"|"link_chat","chat")=>{if op=="link_chat"{let Some(chat)=data::id(&v["id"]).filter(|n|*n!=0)else{drop(s);self.call_fail("Telegram не вернул чат.");return true};r.chat=chat;}if data::id(&v["id"])!=Some(r.chat){return true}if let Some(id)=data::call_id(&v["video_chat"]["group_call_id"]){r.id=Some(id);self.call_request(a,"info",json!({"@type":"getGroupCall","group_call_id":id}));}else if op=="link_chat"{drop(s);self.call_fail("В этой ссылке больше нет действующей комнаты.");return true}else{let t=&v["type"];let req=match t["@type"].as_str(){Some("chatTypeSupergroup")=>data::id(&t["supergroup_id"]).map(|id|json!({"@type":"getSupergroup","supergroup_id":id})),Some("chatTypeBasicGroup")=>data::id(&t["basic_group_id"]).map(|id|json!({"@type":"getBasicGroup","basic_group_id":id})),_=>None};if let Some(q)=req{self.call_request(a,"rights",q);}else{drop(s);self.call_fail("В этом чате нет видеочата.");return true}}},
            ("rights","supergroup"|"basicGroup")=>{let st=&v["status"];let can=st["@type"]=="chatMemberStatusCreator"&&st["is_member"]!=false||st["@type"]=="chatMemberStatusAdministrator"&&st["rights"]["can_manage_video_chats"]==true;let chat=r.chat;drop(s);if !can{self.call_fail("Нет активной комнаты и права создать её.");return true}if self.call_approve("Создать голосовую комнату?",&format!("Открыть видеочат в «{}»? Участники увидят новую комнату. Микрофон будет выключен.",self.call_name(chat)),"Создать")&&self.call_token(token){let s=self.calls.borrow();if let Some(a)=s.call.as_ref(){self.call_request(a,"create_room",json!({"@type":"createVideoChat","chat_id":chat,"title":"","start_date":0,"is_rtmp_stream":false}));}}else if self.call_token(token){self.call_end(false);}return true},
            ("create_room","groupCallId")=>{let Some(id)=data::call_id(&v["id"])else{drop(s);self.call_fail("Telegram не вернул идентификатор комнаты.");return true};r.id=Some(id);self.call_request(a,"info",json!({"@type":"getGroupCall","group_call_id":id}));},
            ("story","story")=>{if !r.live_story||data::id(&v["poster_chat_id"])!=Some(r.chat)||data::id(&v["id"])!=Some(i64::from(r.story_id))||v["content"]["@type"]!="storyContentLive"||data::call_id(&v["content"]["group_call_id"])!=r.id{drop(s);self.call_fail("Прямой эфир больше не доступен.");return true}r.story_protected|=v["can_be_forwarded"]!=true;let protect=r.story_protected;let id=r.id;let h=s.window;drop(s);if protect&&!self.protect_call_window(h,true){self.hide_call_window();self.call_end(true);self.alert("Windows не смогла защитить окно этого прямого эфира.");return true}let s=self.calls.borrow();if let Some(a)=s.call.as_ref(){self.call_request(a,"info",json!({"@type":"getGroupCall","group_call_id":id}));}return true},
            ("info","groupCall")=>{if data::call_id(&v["id"])!=r.id||v["is_active"]!=true||(if r.live_story{v["is_live_story"]!=true}else{v["is_video_chat"]!=true})||v["is_joined"]==true{drop(s);self.call_fail("Комната или эфир недоступны, ещё не начались или уже открыты.");return true}r.info=room_info(v);let chat=r.chat;if r.live_story{drop(s);if self.call_approve("Смотреть прямой эфир?","Вход только как зритель. Микрофон и камера не включаются.","Смотреть")&&self.call_token(token){if !self.call_prepare(token){self.call_fail("Не удалось подготовить эфир.");}}else if self.call_token(token){self.call_end(false);}return true}self.call_request(a,"identities",json!({"@type":"getVideoChatAvailableParticipants","chat_id":chat}));},
            ("identities","messageSenders")=>{let ids=v["senders"].as_array().into_iter().flatten().filter_map(|id|data::sender(id).map(|n|(n,id.clone()))).take(100).collect::<Vec<_>>();drop(s);let items=ids.iter().enumerate().map(|(i,(id,_))|(3000+i,format!("Войти как {}",self.call_name(*id)))).collect::<Vec<_>>();let chosen=self.popup_call(&items);let Some((_,identity))=chosen.checked_sub(3000).and_then(|i|ids.get(i))else{if self.call_token(token){self.call_end(false);}return true};if !self.call_token(token){return true}if self.call_approve("Войти в видеочат?","Микрофон и камера будут выключены. В комнате будет виден выбранный профиль. Включить передачу можно отдельно при наличии прав.","Войти"){if let Some(a)=self.calls.borrow_mut().call.as_mut().filter(|a|a.token==token){if let Target::Room(r)=&mut a.target{r.identity=identity.clone();}}if !self.call_prepare(token)&&self.call_token(token){self.call_fail("Не удалось подготовить комнату.");}}else if self.call_token(token){self.call_end(false);}return true},
            ("join","text")=>{r.join_pending=false;if a.phase==Phase::Ending{let req=Self::discard_req(a,true).unwrap();a.end_sent=self.call_request(a,"discard",req);return true}if a.phase!=Phase::Joining{return true}let Some(payload)=v["text"].as_str().filter(|x|x.len()<=1024*1024&&serde_json::from_str::<Value>(x).is_ok())else{drop(s);self.call_fail("Неверные параметры входа в медиачат.");return true};if a.worker.as_ref().is_none_or(|w|!w.send(Command::GroupConnect(payload.to_owned()))){drop(s);self.call_fail("Не удалось подключить медиачат.");return true}let id=r.id.unwrap();let live=r.live_story;a.phase(Phase::Connecting);if !live{self.call_request(a,"participants",json!({"@type":"loadGroupCallParticipants","group_call_id":id,"limit":100}));}},
            ("mute","ok")=>{if let Some(muted)=r.mute_pending.take(){if muted||r.can_unmute(){if let Some(w)=a.worker.as_ref(){let _=w.send(Command::Mute(muted));}}}},
            ("camera","ok")=>{if let Some(on)=r.camera_pending.take(){r.info["is_my_video_enabled"]=json!(on);if !on||r.can_video(){if let Some(w)=a.worker.as_ref(){let _=w.send(Command::Camera(on));}}}},_=>{}
        }drop(s);self.call_timer();true
    }
    unsafe fn active_button(&self,id:usize){
        if !self.call_allowed(){return}let (token,phase,video,group,muted,camera)={let s=self.calls.borrow();let Some(a)=s.call.as_ref()else{if id==8{let retry=s.last.as_ref().map(|(t,_)|t.clone());drop(s);if let Some(t)=retry{match t{Retry::Peer(p,v)=>self.start_peer_call(p,v),Retry::Room(c)=>self.open_group_call(c),Retry::RoomLink(user,hash)=>{self.open_group_call_link(&json!({"@type":"internalLinkTypeVideoChat","chat_username":user,"invite_hash":hash}));},Retry::LiveStory(c,id,story,protected)=>self.open_live_story(c,id,story,protected),Retry::Conference(input)=>self.start_conference(input)}}}else if id==4{drop(s);self.hide_call_window();}return};(a.token,a.phase,matches!(&a.target,Target::Peer(p) if p.video),a.group(),a.muted,a.camera)};
        match id{1 if phase==Phase::Incoming=>{if self.call_approve("Принять звонок?",if video{"Микрофон включится после соединения. Камера необязательна: можно принимать видео, не передавая своё."}else{"Микрофон включится только после подтверждения соединения."},"Принять")&&self.call_token(token){if !self.call_prepare(token){self.call_fail("Не удалось подготовить звонок.");}}},
            2 if phase==Phase::Connected=>{let mut s=self.calls.borrow_mut();let Some(a)=s.call.as_mut()else{return};let want=!muted;if !want&&a.devices.microphone.is_none(){drop(s);self.alert("Выбери микрофон в меню «Устройства».");return}if let Target::Room(r)=&mut a.target{if r.mute_pending.is_some(){return}if !want&&!r.can_unmute(){drop(s);self.alert("Нет права включить микрофон в этой комнате.");return}let req=json!({"@type":"toggleGroupCallParticipantIsMuted","group_call_id":r.id,"participant_id":r.identity,"is_muted":want});r.mute_pending=Some(want);if want{a.muted=true;if let Some(w)=&a.worker{let _=w.send(Command::Mute(true));}}if !self.call_request(a,"mute",req){if let Target::Room(r)=&mut a.target{r.mute_pending=None;}}}else if let Some(w)=&a.worker{a.device_ui.mic_pending=w.send(Command::Mute(want));}},
            3 if phase==Phase::Connected=>{if !camera&&!self.call_approve("Включить камеру?","Выбранная камера станет видна участникам текущего вызова. Файлы и записи не создаются.","Включить"){return}if !self.call_token(token){return}let mut s=self.calls.borrow_mut();let Some(a)=s.call.as_mut()else{return};if a.phase!=Phase::Connected||a.camera!=camera||a.input_reason(DeviceKind::Camera).is_some(){return}let on=!camera;if on&&a.devices.camera.is_none(){drop(s);self.alert("Выбери камеру в меню «Устройства».");return}if let Target::Room(r)=&mut a.target{if r.camera_pending.is_some(){return}if on&&!r.can_video(){drop(s);self.alert("Нет права передавать видео в этой комнате.");return}let req=json!({"@type":"toggleGroupCallIsMyVideoEnabled","group_call_id":r.id,"is_my_video_enabled":on});r.camera_pending=Some(on);if !on{a.camera=false;if let Some(w)=&a.worker{let _=w.send(Command::Camera(false));}}if !self.call_request(a,"camera",req){if let Target::Room(r)=&mut a.target{r.camera_pending=None;}}}else if let Some(w)=&a.worker{a.device_ui.camera_pending=w.send(Command::Camera(on));}},
            9 if phase==Phase::Connected=>self.share_toggle(),7 if phase==Phase::Connected=>self.runtime_devices(),4=>self.call_end(false),6 if group&&phase==Phase::Connected=>{
                let (invite,owned,call_id)={let s=self.calls.borrow();let Some(a)=s.call.as_ref()else{return};let Target::Room(r)=&a.target else{return};let Some(c)=&r.conference else{return};(c.invite.clone(),r.info["is_owned"]==true,r.id)};
                let mut options=vec![];if !invite.is_empty(){options.push((1,"Скопировать ссылку приглашения".into()));}if owned{options.push((2,"Завершить конференцию для всех".into()));}options.push((3,"Закрыть".into()));let chosen=self.popup_call(&options);if !self.call_token(token){return}if chosen==1&&!invite.is_empty(){if file_ui::clipboard(self.hwnd,&invite).is_ok(){self.alert("Ссылка приглашения скопирована.");}}else if chosen==2&&owned{if self.call_approve("Завершить для всех?","Все участники покинут эту конференцию.","Завершить")&&self.call_token(token){let mut s=self.calls.borrow_mut();if let Some(a)=s.call.as_mut(){let allowed=matches!(&a.target,Target::Room(r) if r.id==call_id&&r.info["is_owned"]==true&&r.conference.is_some());if allowed&&self.call_request(a,"conference_end",json!({"@type":"endGroupCall","group_call_id":call_id})){a.phase(Phase::Ending);s.retire();}}}}
            },5 if group&&phase==Phase::Connected=>{let s=self.calls.borrow();if let Some(a)=s.call.as_ref(){if let Target::Room(r)=&a.target{self.call_request(a,"participants",json!({"@type":"loadGroupCallParticipants","group_call_id":r.id,"limit":100}));}}},_=>{}
        }self.call_timer();
    }
    pub unsafe fn call_tick(&self){
        let mut changed=false;
        if !self.call_allowed(){let has=self.calls.borrow().call.as_ref().is_some_and(|a|a.phase!=Phase::Ending)||self.calls.borrow().job.is_some();if has{self.call_stop();}}
        {let mut s=self.calls.borrow_mut();if let Some(a)=s.call.as_mut(){let allowed=a.share_allowed();if let Some(tx)=a.share.as_mut(){let privacy=tx.guard.as_mut().is_none_or(|g|g.refresh().is_ok());if !allowed||!privacy{Self::request_share_stop(a);}if a.share.as_ref().is_some_and(|x|x.stopping&&x.since.elapsed()>Duration::from_secs(30)){drop(s);self.call_fail("Истекло время остановки демонстрации; звонок завершён.");return;}if !self.share_end_request(a){drop(s);self.call_fail("Не удалось остановить демонстрацию в Telegram; звонок завершён.");return}if a.share.as_ref().is_some_and(ScreenShare::finished){a.share.take();}}}}
        let job_result={let s=self.calls.borrow();s.job.as_ref().and_then(|j|match j.rx.try_recv(){Ok(r)=>Some(r),Err(mpsc::TryRecvError::Disconnected)=>Some(Err("Проверка устройств прервана.".into())),_=>None})};if let Some(result)=job_result{changed=true;if let Some(j)=self.calls.borrow_mut().job.take(){let _=j.thread.join();}if self.call_allowed(){match result{Ok(DeviceResult::Catalog(c))=>self.device_menu(c),Ok(DeviceResult::Test(text))|Err(text)=>self.alert(&text)}}}
        loop{let event={let s=self.calls.borrow();s.call.as_ref().and_then(|a|a.worker.as_ref()).map(|w|w.events.try_recv())};let event=match event{Some(Ok(e))=>e,Some(Err(mpsc::TryRecvError::Disconnected))=>{self.call_fail("Медиасеанс остановлен.");return},_=>break};
            changed=true;if let Event::Catalog(c)=event{let (token,video,group,old)={let s=self.calls.borrow();let Some(a)=s.call.as_ref()else{return};(a.token,matches!(&a.target,Target::Peer(p) if p.video),a.group(),s.selection.clone())};let incoming=self.calls.borrow().call.as_ref().is_some_and(|a|matches!(&a.target,Target::Peer(p) if !p.outgoing&&p.video));let selected=self.choose_devices(&c,&old,video,group,incoming);if !self.call_token(token){return}let Some(selected)=selected else{self.call_end(false);return};let mut s=self.calls.borrow_mut();s.selection=selected.clone();let a=s.call.as_mut().unwrap();a.device_ui.observe(&c,&selected);a.devices=selected.clone();if a.worker.as_ref().is_none_or(|w|!w.send(Command::Select(selected))){drop(s);self.call_fail("Медиасеанс недоступен.");return}a.since=Instant::now();continue}
            if let Event::RuntimeCatalog(serial,c)=event{self.runtime_device_choice(serial,c);continue}
            let mut s=self.calls.borrow_mut();let Some(a)=s.call.as_mut()else{return};
            let applied=a.apply_indicators(&event);
            match event{
                Event::DeviceChanged(_,devices) if applied=>s.selection=devices,
                Event::Prepared(protocol)=>{let Target::Peer(p)=&a.target else{continue};if a.phase!=Phase::Preparing{continue}let req=if p.outgoing{json!({"@type":"createCall","user_id":p.user,"protocol":protocol,"is_video":p.video})}else{json!({"@type":"acceptCall","call_id":p.id,"protocol":protocol})};let outgoing=p.outgoing;a.camera=p.video&&a.devices.camera.is_some();if !self.call_request(a,if outgoing{"create"}else{"accept"},req){drop(s);self.call_fail("Не удалось отправить звонок.");return}a.request_sent=true;a.phase(if outgoing{Phase::Ringing}else{Phase::Exchanging});},
                Event::GroupPrepared(payload)=>{let Target::Room(r)=&a.target else{continue};if a.phase!=Phase::Preparing{continue}let Some(join)=data::group_join_payload(&payload,true,false)else{drop(s);self.call_fail("Не удалось подготовить параметры видеочата.");return};let (op,req)=if let Some(c)=&r.conference{if let Some(input)=&c.input{("conference_join",json!({"@type":"joinGroupCall","input_group_call":input,"join_parameters":join}))}else{("conference_create",json!({"@type":"createGroupCall","join_parameters":join}))}}else if r.live_story{("join",json!({"@type":"joinLiveStory","group_call_id":r.id,"join_parameters":join}))}else{("join",json!({"@type":"joinVideoChat","group_call_id":r.id,"participant_id":r.identity,"join_parameters":join,"invite_hash":r.invite_hash}))};if !self.call_request(a,op,req){drop(s);self.call_fail("Не удалось отправить вход в комнату.");return}a.request_sent=true;if let Target::Room(r)=&mut a.target{r.join_pending=true;}a.phase(Phase::Joining);},
                Event::Signal(sig)=>{let Target::Peer(p)=&a.target else{continue};let Some(id)=p.id else{drop(s);self.call_fail("Нет идентификатора звонка.");return};if !self.call_request(a,"signal",json!({"@type":"sendCallSignalingData","call_id":id,"data":data::b64_encode(&sig)})){drop(s);self.call_fail("Не удалось передать сигнал.");return}},
                Event::Connected=>if a.phase==Phase::Connecting||a.phase==Phase::Connected{let authorized=match &mut a.target{Target::Room(r)=>if let Some(c)=&mut r.conference{c.media_connected=true;c.ready()}else{true},_=>true};if authorized{if a.connected.is_none(){a.connected=Some(Instant::now());}a.note.clear();a.phase(Phase::Connected);}else{a.note="RTC подключён; ожидаем подтверждение списка E2E-участников.".into();}},
                Event::PlaybackStarted=>if a.phase==Phase::Connected{if let Target::Room(r)=&mut a.target{if r.live_story&&!r.story_open&&self.send(json!({"@type":"openStory","story_poster_chat_id":r.chat,"story_id":r.story_id,"@extra":{"op":"room_story_open"}})){r.story_open=true;}}},
                Event::Camera(on)=>{if !on{if let Target::Room(r)=&mut a.target{if r.info["is_my_video_enabled"]==true&&r.camera_pending.is_none(){let req=json!({"@type":"toggleGroupCallIsMyVideoEnabled","group_call_id":r.id,"is_my_video_enabled":false});self.call_request(a,"camera",req);}}}},
                Event::CameraError(_)=>{if let Target::Room(r)=&mut a.target{if r.info["is_my_video_enabled"]==true{let req=json!({"@type":"toggleGroupCallIsMyVideoEnabled","group_call_id":r.id,"is_my_video_enabled":false});r.camera_pending=Some(false);self.call_request(a,"camera",req);}}drop(s);},
                Event::SharePrepared(serial,payload)=>{if a.share.as_ref().is_some_and(|x|x.serial==serial&&!x.stopping)&&a.share_allowed(){let id=if let Target::Room(r)=&a.target{r.id}else{None};if let (Some(id),Some(ssrc))=(id,share_payload(&payload)){if self.room_request(a,"share_start",json!({"@type":"startGroupCallScreenSharing","group_call_id":id,"audio_source_id":ssrc,"payload":payload}),serial){a.share.as_mut().unwrap().td_pending=true;}else{Self::request_share_stop(a);}}else{Self::request_share_stop(a);}}else{Self::request_share_stop(a);}},
                Event::ShareStopped(..) if applied=>{
                    if !self.share_end_request(a){drop(s);self.call_fail("Не удалось остановить демонстрацию в Telegram; звонок завершён.");return}
                    if a.share.as_ref().is_some_and(ScreenShare::finished){a.share.take();}
                },
                Event::Failed(msg)=>{drop(s);self.call_fail(msg);return},Event::GroupMode(mode)=>{if let Target::Room(r)=&mut a.target{r.mode=mode;r.sources_dirty=true;}},
                Event::Participants=>{if let Target::Room(r)=&mut a.target{if !r.live_story&&r.loaded_at.elapsed()>Duration::from_secs(1)&&r.info["loaded_all_participants"]!=true{r.loaded_at=Instant::now();let id=r.id;self.call_request(a,"participants",json!({"@type":"loadGroupCallParticipants","group_call_id":id,"limit":100}));}}},
                Event::VideoSources(entries)=>{if let Target::Room(r)=&mut a.target{r.video_sources=entries;}},
                Event::Timestamp=>{if let Target::Room(r)=&mut a.target{if !r.timestamp_pending{let id=r.id;r.timestamp_pending=true;self.call_request(a,"timestamp",json!({"@type":"getGroupCallStreams","group_call_id":id}));}}},
                Event::Segment(seg)=>{if let Target::Room(r)=&mut a.target{let worker=a.worker.as_ref().unwrap();if r.segments.len()>=12{let _=worker.send(Command::Segment(seg,0,vec![]));}else if let Some(req)=seg.request(r.id.unwrap_or(0)){let seq=NEXT.fetch_add(1,Ordering::Relaxed);r.segments.insert(seq,(seg,Instant::now()));if !self.room_request(a,"segment",req,seq){if let Target::Room(r)=&mut a.target{r.segments.remove(&seq);}let _=worker.send(Command::Segment(seg,0,vec![]));}}}},_=>{}
            }
        }
        {let mut s=self.calls.borrow_mut();if let Some(a)=s.call.as_mut(){if a.phase==Phase::Incoming&&self.call_allowed()&&a.ring.elapsed()>Duration::from_secs(3)&&matches!(&a.target,Target::Peer(p) if p.id.is_some_and(|id|self.notice_ring_allowed(id))){a.ring=Instant::now();MessageBeep(MB_ICONINFORMATION);}if let Target::Room(r)=&mut a.target{if !r.segments.is_empty(){let stale=r.segments.iter().filter(|(_,(_,at))|at.elapsed()>Duration::from_secs(10)).map(|(key,_)|*key).collect::<Vec<_>>();for key in stale{if let Some((seg,_))=r.segments.remove(&key){if let Some(w)=a.worker.as_ref(){let _=w.send(Command::Segment(seg,0,vec![]));}}}}if r.sources_dirty&&r.mode==1&&r.last_sources.elapsed()>Duration::from_millis(300)&&matches!(a.phase,Phase::Connected|Phase::Connecting){let mut videos=Vec::new();let mut audio=Vec::new();let mut participants=r.participants.values().collect::<Vec<_>>();participants.sort_by_key(|p|if data::sender(&p["participant_id"])==r.focus_owner{0}else{1});for p in participants{if p["is_current_user"]==true{continue}if let Some(owner)=data::sender(&p["participant_id"]){if r.conference.as_ref().is_some_and(|c|owner<=0||!c.members.contains(&owner)){continue}for k in ["video_info","screen_sharing_video_info"]{if videos.len()<8{if let Some(v)=data::group_video(owner,&p[k]){videos.push(v);}}}if let Some(ssrc)=data::id(&p["audio_source_id"]).and_then(|v|i32::try_from(v).ok()).filter(|n|*n!=0){audio.push((owner,ssrc));}if r.conference.is_some(){if let Some(ssrc)=data::id(&p["screen_sharing_audio_source_id"]).and_then(|v|i32::try_from(v).ok()).filter(|n|*n!=0){audio.push((owner,ssrc));}}}}if let Some(w)=&a.worker{if w.send(Command::GroupSources(videos,audio)){r.sources_dirty=false;r.last_sources=Instant::now();}}}}}}
        let expired={let s=self.calls.borrow();s.call.as_ref().is_some_and(|a|a.phase!=Phase::Connected&&!self.busy.get()&&a.since.elapsed()>Duration::from_secs(match a.phase{Phase::Incoming|Phase::Ringing=>90,Phase::Preparing=>120,Phase::Ending=>30,_=>50}))};if expired{let ending=self.calls.borrow().call.as_ref().is_some_and(|v|matches!(v.phase,Phase::Incoming|Phase::Ending));if ending{{let mut s=self.calls.borrow_mut();let deferred=s.call.as_ref().and_then(|a|match &a.target{Target::Room(r) if r.conference.is_some()=>r.id.map(|id|(a.token,a.profile.clone(),id)),_=>None});if let Some((token,p,id))=deferred{s.remember_conference(token,p,Some(id));}}self.call_done("Звонок завершён или истекло время ожидания.");}else{self.call_fail("Истекло время ожидания соединения.");}}
        // Retry only explicitly cancelled conference memberships allocated by this
        // profile, bounded to 5 requests. Keep blocking a new conference until
        // server confirms leave, or the profile is disconnected/reset.
        {let mut s=self.calls.borrow_mut();if let Some(profile)=self.profile(){for (&token,x) in s.abandoned_leaves.iter_mut(){if x.profile==profile&&x.attempts<5&&x.last.elapsed()>=Duration::from_secs(5){x.last=Instant::now();if self.send(json!({"@type":"leaveGroupCall","group_call_id":x.id,"@extra":{"op":"room_call","action":"discard","token":token,"profile":profile.id,"group":x.id}})){x.attempts+=1;}}}}}
        let s=self.calls.borrow();let window=s.window;if let Some(w)=s.call.as_ref().and_then(|a|a.worker.as_ref()){w.frames.preview_screen(!window.is_null()&&IsWindowVisible(window)!=0&&IsIconic(window)==0);}let pending=s.call.is_some()||s.job.is_some()||s.abandoned_leaves.values().any(|x|x.attempts<5);drop(s);if !window.is_null(){self.update_call_window(window,changed);}if !pending{KillTimer(self.hwnd,timer_ids::CALLS);}if changed{self.redraw();}
    }
    pub fn call_control_visible(&self)->bool{!self.locked.get()&&self.model.try_borrow().is_ok_and(|m|!m.stream)&&self.calls.borrow().call.is_some()}
    pub fn call_control_hit(&self,x:i32,y:i32)->bool{let g=self.geo.get();self.call_control_visible()&&(g.w-144..g.w-6).contains(&x)&&(9..HEAD-7).contains(&y)}
    pub unsafe fn draw_call_control(&self,p:&Pen){
        if !self.call_control_visible(){return}
        let g=p.g;let t=view::theme();let s=self.calls.borrow();let Some(v)=s.call.as_ref()else{return};
        let incoming=v.phase==Phase::Incoming;
        let (bg,ink)=if incoming{(t.accent,t.on_accent)}else{(t.picked,t.accent)};
        let title=if incoming{"Входящий"}else if v.share.as_ref().is_some_and(|x|x.active){"Мой экран"}else if v.phase==Phase::Ending{"Выход…"}else{"К звонку"};
        p.pill(g.w-144,9,138,HEAD-16,(HEAD-16)/2,bg,t.base);
        p.text(g.w-140,10,30,HEAD-18,"\u{e717}",ICON,ink,DT_CENTER);
        p.text(g.w-112,9,98,HEAD-16,title,BOLD,ink,DT_CENTER);
    }
    pub unsafe fn call_menu(&self){if !self.call_allowed(){return}if self.calls.borrow().call.is_some(){self.show_call_window(false);return}let items=vec![(1,"Создать зашифрованную конференцию".into()),(2,"Войти в конференцию по ссылке".into()),(3,"Журнал звонков".into())];match self.popup_call(&items){3=>self.call_log_open(),1=>self.start_conference(None),2=>{let old=self.busy.replace(true);let link=modal::prompt(self.hwnd,"Войти в E2E-конференцию","Ссылка Telegram t.me/call/…",false,1024);self.busy.set(old||self.locked.get());if let Some(mut link)=link{let parsed=data::conference_slug(link.trim()).map(|slug|format!("https://t.me/call/{slug}"));config::wipe(&mut link);if let Some(mut link)=parsed{let ok=self.group_link_native(&link);config::wipe(&mut link);if !ok{self.alert("Не удалось проверить приглашение Telegram.");}}else{self.alert("Введи ссылку Telegram на отдельную конференцию.");}}},_=>{}}}
    unsafe fn show_call_window(&self,incoming:bool){if self.locked.get(){return}let (w,protected)={let s=self.calls.borrow();(s.window,s.call.as_ref().is_some_and(|a|matches!(&a.target,Target::Room(r) if r.story_protected)))};if !w.is_null()&&IsWindow(w)!=0{if protected&&!self.protect_call_window(w,true){self.hide_call_window();self.call_end(true);self.alert("Windows не смогла защитить окно этого эфира.");return}if !protected&&!self.calls.borrow().call.as_ref().is_some_and(|a|a.share.as_ref().is_some_and(|x|x.guard.is_some())){SetWindowDisplayAffinity(w,WDA_NONE);}self.sync_call_controls(w);InvalidateRect(w,null(),0);ShowWindow(w,if incoming{SW_SHOWNOACTIVATE}else{SW_SHOW});if !incoming{SetForegroundWindow(w);self.focus_call_control(w);}return}let inst=GetModuleHandleW(null());let cls=w!("HadalCallNative");let wc=WNDCLASSW{lpfnWndProc:Some(call_proc),hInstance:inst,lpszClassName:cls,hCursor:LoadCursorW(null_mut(),IDC_ARROW),..zeroed()};RegisterClassW(&wc);let h=CreateWindowExW(WS_EX_TOOLWINDOW,cls,w!("Hadal · Звонок"),WS_OVERLAPPEDWINDOW|WS_CLIPCHILDREN,CW_USEDEFAULT,CW_USEDEFAULT,scale(860,GetDpiForWindow(self.hwnd).max(96)as i32),scale(635,GetDpiForWindow(self.hwnd).max(96)as i32),self.hwnd,null_mut(),inst,(self as *const App).cast());if h.is_null(){self.alert("Не удалось открыть окно звонка.");return}self.calls.borrow_mut().window=h;if !self.create_call_controls(h){self.hide_call_window();self.call_end(true);self.alert("Не удалось создать доступные элементы окна звонка.");return}if protected&&!self.protect_call_window(h,true){self.hide_call_window();self.call_end(true);self.alert("Windows не смогла защитить окно этого эфира.");return}self.sync_call_controls(h);ShowWindow(h,if incoming{SW_SHOWNOACTIVATE}else{SW_SHOW});if !incoming{SetForegroundWindow(h);self.focus_call_control(h);}}
    unsafe fn hide_call_window(&self){let h=self.calls.borrow().window;if !h.is_null()&&IsWindow(h)!=0{DestroyWindow(h);}}
    fn call_buttons(&self)->Vec<CallButton>{
        let Ok(s)=self.calls.try_borrow()else{return vec![]};let mut buttons=vec![];let mut add=|id,label,enabled|buttons.push(CallButton{id,label,enabled});
        if let Some(a)=s.call.as_ref(){
            if a.phase==Phase::Incoming{add(1,"Принять",true);}
            if a.phase==Phase::Connected{
                if !a.receive_only(){
                    let mic=a.input_reason(DeviceKind::Microphone);
                    let camera=a.input_reason(DeviceKind::Camera);
                    add(2,mic.unwrap_or(if a.muted{"Включить микрофон"}else{"Выключить микрофон"}),mic.is_none());
                    add(3,camera.unwrap_or(if a.camera{"Выключить камеру"}else{"Включить камеру"}),camera.is_none());
                }
                if a.share_allowed()||a.share.is_some(){add(9,if a.share.as_ref().is_some_and(|x|x.stopping){"Остановка показа…"}else if a.share.is_some(){"Остановить показ"}else{"Показать экран"},!a.share.as_ref().is_some_and(|x|x.stopping));}
                let device_label=match a.device_ui.pending {
                    Some(devices_ui::Request::Switch(..))=>"Смена устройства…",
                    Some(devices_ui::Request::Catalog(..))=>"Проверка устройств…",
                    None if a.needs_input()=>"Выбрать устройство",
                    None=>"Устройства",
                };
                add(7,device_label,a.device_ui.pending.is_none());
                if matches!(&a.target,Target::Room(r) if !r.live_story){add(5,"Обновить участников",true);}
                if matches!(&a.target,Target::Room(r) if r.conference.is_some()){add(6,"Ссылка и действия",true);}
            }
            if a.phase!=Phase::Ending{add(4,if a.phase==Phase::Incoming{"Отклонить"}else{"Завершить звонок"},true);}else{add(10,"Скрыть",true);}
        }else{if let Some((target,_))=&s.last{add(8,if matches!(target,Retry::Conference(None)){"Новая конференция"}else{"Повторить"},true);}add(4,"Закрыть",true);}
        buttons
    }
    unsafe fn create_call_controls(&self,hwnd:HWND)->bool{
        use windows_sys::Win32::UI::Shell::SetWindowSubclass;
        let instance=GetModuleHandleW(null());
        for id in 1..=10usize{
            let style=if matches!(id,1|8){BS_DEFPUSHBUTTON}else{BS_PUSHBUTTON};
            let h=CreateWindowExW(0,w!("BUTTON"),null(),WS_CHILD|WS_TABSTOP|style as u32|BS_MULTILINE as u32,0,0,0,0,hwnd,id as HMENU,instance,null());
            if h.is_null()||SetWindowSubclass(h,Some(call_child_proc),1,0)==0{return false}
        }
        for id in [CALL_TITLE,CALL_STATUS,CALL_CODE,CALL_DETAIL,CALL_PARTICIPANTS_LABEL]{
            let h=CreateWindowExW(0,w!("STATIC"),null(),WS_CHILD|0x0001|0x0080|0x4000,0,0,0,0,hwnd,id as HMENU,instance,null());
            if h.is_null()||SetWindowSubclass(h,Some(surface::label_proc),1,0)==0{return false}
        }
        let list=CreateWindowExW(0,w!("LISTBOX"),w!("Участники"),WS_CHILD|WS_TABSTOP|WS_VSCROLL|(LBS_NOTIFY|LBS_NOINTEGRALHEIGHT|LBS_OWNERDRAWFIXED|LBS_HASSTRINGS) as u32,0,0,0,0,hwnd,CALL_PARTICIPANTS as HMENU,instance,null());
        if list.is_null()||SetWindowSubclass(list,Some(call_child_proc),1,0)==0{return false}
        crate::visual_system::dialog_theme(hwnd);true
    }
    unsafe fn focus_next_call_control(&self,hwnd:HWND,current:HWND,backwards:bool){
        let mut ids=self.call_buttons().into_iter().filter(|b|b.enabled).map(|b|b.id).collect::<Vec<_>>();
        let list=GetDlgItem(hwnd,CALL_PARTICIPANTS as i32);if !list.is_null()&&IsWindowVisible(list)!=0{ids.insert(0,CALL_PARTICIPANTS);}
        let controls=ids.into_iter().map(|id|GetDlgItem(hwnd,id as i32)).filter(|h|!h.is_null()&&IsWindowVisible(*h)!=0&&windows_sys::Win32::UI::Input::KeyboardAndMouse::IsWindowEnabled(*h)!=0).collect::<Vec<_>>();
        if controls.is_empty(){return}
        let n=controls.len();let selected=controls.iter().position(|h|*h==current).map(|i|if backwards{(i+n-1)%n}else{(i+1)%n}).unwrap_or(if backwards{n-1}else{0});SetFocus(controls[selected]);
    }
    unsafe fn focus_call_control(&self,hwnd:HWND){let focus=GetFocus();if focus.is_null()||GetParent(focus)!=hwnd{self.focus_next_call_control(hwnd,null_mut(),false);}}
    unsafe fn sync_call_controls(&self,hwnd:HWND){
        if hwnd.is_null()||IsWindow(hwnd)==0{return}let mut bounds=zeroed();GetClientRect(hwnd,&mut bounds);let dpi=GetDpiForWindow(hwnd).max(96)as i32;let g=Geo::from_pixels(bounds.right,bounds.bottom,dpi);
        let allowed=self.call_allowed();let buttons=if allowed{self.call_buttons()}else{vec![]};let scale_value=crate::visual_system::text_scale();let (footer,rects)=button_rects(g.w,g.h,buttons.len(),scale_value);
        let (title,status,code,detail,participant_label,participants,selected,has_room)={
            let Ok(s)=self.calls.try_borrow()else{return};
            if !allowed{("Звонок".into(),"Устройства отключаются…".into(),String::new(),String::new(),String::new(),Vec::new(),None,false)}
            else if let Some(a)=s.call.as_ref(){
                let name=match &a.target{Target::Peer(p)=>self.call_name(p.user),Target::Room(r)=>if r.conference.is_some(){"Защищённая конференция".into()}else{self.call_name(r.chat)}};
                let status=a.status_line();
                let fingerprint=match &a.target{Target::Peer(p)=>p.emojis.join(" "),Target::Room(r)=>r.conference.as_ref().map(|c|if c.emojis.len()==4{format!("Сверь код · {} (поколение {})",c.emojis.join(" "),c.generation)}else{"Код сверки E2E ещё не получен".into()}).unwrap_or_default()};
                let detail=a.detail_line();
                if let Target::Room(r)=&a.target{if !r.live_story{
                    let count=r.conference.as_ref().map_or_else(||r.info["participant_count"].as_i64().unwrap_or(0),|c|c.members.len() as i64);
                    let mut rows=vec![surface::Participant{id:0,name:"Все участники".into(),voice:surface::Voice::Idle}];
                    for (id,p) in room_rows(r){
                        let mut name=if id<=0{format!("Участник {id}")}else{notice_data::safe_text(&self.call_name(id),120)};
                        if p.is_some_and(|p|p["is_current_user"]==true)||r.conference.as_ref().is_some_and(|c|c.me==id){name.push_str(" (ты)");}
                        let voice=if p.is_some_and(|p|p["is_speaking"]==true){surface::Voice::Speaking}
                            else if p.is_some_and(|p|p["is_muted_for_all_users"]==true){surface::Voice::Muted}
                            else{surface::Voice::Idle};
                        rows.push(surface::Participant{id,name,voice});
                    }
                    let selected=r.focus_owner.filter(|id|rows.iter().any(|row|row.id==*id)).or(Some(0));
                    (notice_data::safe_text(&name,140),status,fingerprint,detail,format!("Участники · {count}"),rows,selected,true)
                }else{(name,status,fingerprint,detail,String::new(),vec![],None,false)}}else{(name,status,fingerprint,detail,String::new(),vec![],None,false)}
            }else{("Звонок".into(),s.last.as_ref().map(|(_,m)|m.clone()).unwrap_or("Звонок завершён.".into()),String::new(),String::new(),String::new(),vec![],None,false)}
        };
        let Ok(mut s)=self.calls.try_borrow_mut()else{return};let ui=&mut s.ui;ui.last_sync=Some(Instant::now());
        let layout=ui_data::Layout::new(g.w,footer,scale_value,!code.is_empty(),!detail.is_empty(),has_room);
        if layout!=ui.layout {ui.layout=layout;InvalidateRect(hwnd,null(),0);}
        let palette=surface::palette_key();
        let refresh=ui.palette.replace(palette).is_some_and(|old|old!=palette);
        if ui.fonts.is_none()||ui.dpi!=dpi||ui.scale!=scale_value{
            let fonts=Fonts::new(dpi);
            if !fonts.0.iter().any(|f|f.is_null()){
                for id in (1..=10).chain([CALL_TITLE,CALL_STATUS,CALL_CODE,CALL_DETAIL,CALL_PARTICIPANTS_LABEL,CALL_PARTICIPANTS]){
                    let h=GetDlgItem(hwnd,id as i32);
                    let index=match id{CALL_TITLE=>TITLE,1..=10|CALL_PARTICIPANTS_LABEL=>BOLD,_=>SUB};
                    if !h.is_null(){SendMessageW(h,WM_SETFONT,fonts.0[index] as usize,0);InvalidateRect(h,null(),0);}
                }
                ui.fonts=Some(fonts);ui.dpi=dpi;ui.scale=scale_value;
            }
        }
        let old_focus=GetFocus();
        let place=|id:usize,r:[i32;4],visible:bool,text:Option<&str>,enabled:bool|{
            let h=GetDlgItem(hwnd,id as i32);if h.is_null(){return}
            if let Some(text)=text{
                if surface::set_text(h,text) {
                    if id==4{visual_system::dialog_danger(h,matches!(text,"Отклонить"|"Завершить звонок"));}
                    if id==9{
                        let style=if text=="Остановить показ"{BS_DEFPUSHBUTTON}else{BS_PUSHBUTTON};
                        SendMessageW(h,BM_SETSTYLE,(style|BS_MULTILINE)as usize,1);
                    }
                }
            }
            if windows_sys::Win32::UI::Input::KeyboardAndMouse::IsWindowEnabled(h)!=(enabled as i32){EnableWindow(h,enabled as i32);}
            let was=GetWindowLongPtrW(h,GWL_STYLE)as u32&WS_VISIBLE!=0;
            if visible{let r=g.rect(r[0],r[1],r[2].max(1),r[3].max(1));let mut before:RECT=zeroed();GetWindowRect(h,&mut before);let mut pos=POINT{x:before.left,y:before.top};ScreenToClient(hwnd,&mut pos);
                if pos.x!=r.left||pos.y!=r.top||before.right-before.left!=r.right-r.left||before.bottom-before.top!=r.bottom-r.top{SetWindowPos(h,null_mut(),r.left,r.top,r.right-r.left,r.bottom-r.top,SWP_NOZORDER|SWP_NOACTIVATE);}
            }
            if was!=visible{ShowWindow(h,if visible{SW_SHOWNOACTIVATE}else{SW_HIDE});}
        };
        for id in 1..=10usize{if let Some((i,b))=buttons.iter().enumerate().find(|(_,b)|b.id==id){place(id,rects[i],true,Some(b.label),b.enabled);}else{place(id,[0,0,0,0],false,None,false);}}
        place(CALL_TITLE,layout.title,true,Some(&title),true);
        place(CALL_STATUS,layout.status,true,Some(&status),true);
        place(CALL_CODE,layout.code,!code.is_empty(),Some(&code),true);
        place(CALL_DETAIL,layout.note,!detail.is_empty(),Some(&detail),true);
        place(CALL_PARTICIPANTS_LABEL,layout.participants,has_room,Some(&participant_label),true);
        place(CALL_PARTICIPANTS,layout.list,has_room,None,has_room);
        let list=GetDlgItem(hwnd,CALL_PARTICIPANTS as i32);
        if !list.is_null()&&has_room{
            let height=g.s((28*i32::from(scale_value)/100+8).min(layout.list[3]).max(24));
            if SendMessageW(list,LB_GETITEMHEIGHT,0,0)!=height as isize{
                SendMessageW(list,LB_SETITEMHEIGHT,0,height as isize);
            }
        }
        if !list.is_null()&&ui.participants!=participants{
            let top=SendMessageW(list,LB_GETTOPINDEX,0,0).max(0)as usize;
            let old_top=ui.participants.get(top).map(|p|p.id);
            // WM_SETREDRAW(TRUE) adds WS_VISIBLE. Leave hidden lists hidden
            // when the room closes, the profile locks or a peer call starts.
            if has_room{SendMessageW(list,WM_SETREDRAW,0,0);}
            SendMessageW(list,LB_RESETCONTENT,0,0);
            let mut inserted=true;
            for participant in &participants{
                let label=participant.label();
                let row=SendMessageW(list,LB_ADDSTRING,0,accounts::wide(&label).as_ptr()as isize);
                if row<0{inserted=false;break}
                SendMessageW(list,LB_SETITEMDATA,row as usize,participant.voice as isize);
            }
            if !inserted{SendMessageW(list,LB_RESETCONTENT,0,0);}
            if let Some(old)=old_top.and_then(|id|participants.iter().position(|p|p.id==id)){SendMessageW(list,LB_SETTOPINDEX,old,0);}
            ui.badges=std::array::from_fn(|i|participants.get(i+1).map(|p|live::initials(&p.name)).unwrap_or_default());
            ui.participants=if inserted{participants}else{vec![]};ui.selected=None;
            if has_room{SendMessageW(list,WM_SETREDRAW,1,0);InvalidateRect(list,null(),0);}
        }
        if !list.is_null()&&ui.selected!=selected{let row=selected.and_then(|id|ui.participants.iter().position(|p|p.id==id));SendMessageW(list,LB_SETCURSEL,row.unwrap_or(usize::MAX),0);ui.selected=selected;}
        drop(s);
        if refresh{SendMessageW(hwnd,WM_THEMECHANGED,0,0);}
        if !old_focus.is_null()&&GetParent(old_focus)==hwnd&&(IsWindowVisible(old_focus)==0||IsWindowEnabled(old_focus)==0){
            let focused=GetFocus();
            if focused.is_null()||focused==old_focus||focused==hwnd{self.focus_next_call_control(hwnd,old_focus,false);}
        }
    }
    unsafe fn participant_select(&self,hwnd:HWND){
        let list=GetDlgItem(hwnd,CALL_PARTICIPANTS as i32);if list.is_null(){return}let row=SendMessageW(list,LB_GETCURSEL,0,0);if row<0{return}
        let mut s=self.calls.borrow_mut();let Some(owner)=s.ui.participants.get(row as usize).map(|p|p.id)else{return};let Some(a)=s.call.as_mut()else{return};let Target::Room(r)=&mut a.target else{return};
        if owner!=0&&!room_rows(r).iter().any(|(id,_)|*id==owner){return}
        r.focus_owner=(owner!=0).then_some(owner);r.sources_dirty=true;s.ui.selected=Some(owner);drop(s);self.call_timer();
    }
}
fn room_rows(r:&Room)->Vec<(i64,Option<&Value>)>{let mut rows=if let Some(c)=&r.conference{c.members.iter().map(|id|(*id,r.participants.get(id))).collect::<Vec<_>>()}else{r.participants.iter().map(|(id,p)|(*id,Some(p))).collect::<Vec<_>>()};rows.sort_by(|(_,a),(_,b)|b.and_then(|p|p["order"].as_str()).unwrap_or("").cmp(a.and_then(|p|p["order"].as_str()).unwrap_or("")));rows}
unsafe fn draw_frame(dc:HDC,f:&data::VideoFrame,r:RECT){let w=r.right-r.left;let h=r.bottom-r.top;if w<=0||h<=0||f.width==0||f.height==0{return}let (dw,dh)=if i64::from(w)*i64::from(f.height)>i64::from(h)*i64::from(f.width){((i64::from(h)*i64::from(f.width)/i64::from(f.height))as i32,h)}else{(w,(i64::from(w)*i64::from(f.height)/i64::from(f.width))as i32)};let info=BITMAPINFO{bmiHeader:BITMAPINFOHEADER{biSize:std::mem::size_of::<BITMAPINFOHEADER>()as u32,biWidth:f.width as i32,biHeight:-(f.height as i32),biPlanes:1,biBitCount:32,biCompression:BI_RGB,..zeroed()},..zeroed()};SetStretchBltMode(dc,HALFTONE);StretchDIBits(dc,r.left+(w-dw)/2,r.top+(h-dh)/2,dw,dh,0,0,f.width as i32,f.height as i32,f.pixels.as_ptr().cast(),&info,DIB_RGB_COLORS,SRCCOPY);}
unsafe extern "system" fn call_child_proc(hwnd:HWND,msg:u32,wp:WPARAM,lp:LPARAM,id:usize,_:usize)->LRESULT{
    use windows_sys::Win32::UI::Shell::{DefSubclassProc,RemoveWindowSubclass};
    let parent=GetParent(hwnd);
    match msg{
        WM_KEYDOWN if matches!(wp as u16,0x4d|0x56|0x44)&&GetDlgCtrlID(hwnd)!=CALL_PARTICIPANTS as i32&&lp&(1<<30)==0&&GetKeyState(VK_CONTROL as i32)>=0=>SendMessageW(parent,msg,wp,lp),
        WM_KEYDOWN if wp as u16==VK_TAB=>{let backwards=windows_sys::Win32::UI::Input::KeyboardAndMouse::GetKeyState(VK_SHIFT as i32)<0;if let Some(app)=(GetWindowLongPtrW(parent,GWLP_USERDATA)as *const App).as_ref(){app.focus_next_call_control(parent,hwnd,backwards);}0},
        WM_KEYDOWN if wp as u16==VK_ESCAPE=>{ShowWindow(parent,SW_HIDE);0},
        WM_CHAR if matches!(wp as u16,9|13|27)=>0,
        WM_KEYDOWN if wp as u16==VK_RETURN=>{if GetDlgCtrlID(hwnd)==CALL_PARTICIPANTS as i32{SendMessageW(parent,WM_COMMAND,CALL_PARTICIPANTS|((LBN_SELCHANGE as usize)<<16),hwnd as isize);}else{SendMessageW(hwnd,BM_CLICK,0,0);}0},
        WM_NCDESTROY=>{RemoveWindowSubclass(hwnd,Some(call_child_proc),id);DefSubclassProc(hwnd,msg,wp,lp)},
        _=>DefSubclassProc(hwnd,msg,wp,lp)
    }
}
unsafe extern "system" fn call_proc(hwnd:HWND,msg:u32,wp:WPARAM,lp:LPARAM)->LRESULT{
 if msg==WM_NCCREATE{let c=&*(lp as *const CREATESTRUCTW);SetWindowLongPtrW(hwnd,GWLP_USERDATA,c.lpCreateParams as isize);}
 let ptr=GetWindowLongPtrW(hwnd,GWLP_USERDATA)as *const App;let Some(app)=ptr.as_ref()else{return DefWindowProcW(hwnd,msg,wp,lp)};
 match msg{
    WM_PAINT=>{let mut p:PAINTSTRUCT=zeroed();let dc=BeginPaint(hwnd,&mut p);app.render_call(hwnd,dc);EndPaint(hwnd,&p);0},
    WM_PRINTCLIENT=>{app.render_call(hwnd,wp as HDC);0},
    WM_DRAWITEM=>surface::draw_participant(app,lp),
    WM_ERASEBKGND=>1,
    WM_GETMINMAXINFO=>{let m=&mut*(lp as *mut MINMAXINFO);let d=GetDpiForWindow(hwnd).max(96)as i32;m.ptMinTrackSize=POINT{x:scale(515,d),y:scale(470,d)};0},
    WM_SIZE=>{if app.calls.try_borrow().is_ok_and(|s|s.window==hwnd){app.sync_call_controls(hwnd);}InvalidateRect(hwnd,null(),0);0},
    WM_DPICHANGED=>{let r=&*(lp as *const RECT);SetWindowPos(hwnd,null_mut(),r.left,r.top,r.right-r.left,r.bottom-r.top,SWP_NOZORDER|SWP_NOACTIVATE);app.sync_call_controls(hwnd);InvalidateRect(hwnd,null(),0);0},
    WM_THEMECHANGED|WM_SETTINGCHANGE|WM_SYSCOLORCHANGE=>{crate::visual_system::refresh_current();app.sync_call_controls(hwnd);RedrawWindow(hwnd,null(),null_mut(),RDW_INVALIDATE|RDW_ALLCHILDREN);DefWindowProcW(hwnd,msg,wp,lp)},
    WM_COMMAND=>{let id=wp&0xffff;let code=(wp>>16)&0xffff;let control=lp as HWND;
        if !control.is_null()&&control==GetDlgItem(hwnd,id as i32)&&app.call_allowed(){
            if id==CALL_PARTICIPANTS&&code==LBN_SELCHANGE as usize{app.participant_select(hwnd);}
            else if code==BN_CLICKED as usize&&(1..=10).contains(&id)&&app.call_buttons().iter().any(|b|b.id==id&&b.enabled){if id==10{ShowWindow(hwnd,SW_HIDE);}else{app.active_button(id);}}
        }0},
    WM_KEYDOWN=>{match wp as u16{VK_ESCAPE=>{ShowWindow(hwnd,SW_HIDE);},VK_TAB=>app.focus_call_control(hwnd),0x4d if app.call_allowed()&&app.call_buttons().iter().any(|b|b.id==2&&b.enabled)=>app.active_button(2),0x56 if app.call_allowed()&&app.call_buttons().iter().any(|b|b.id==3&&b.enabled)=>app.active_button(3),0x44 if app.call_allowed()&&app.call_buttons().iter().any(|b|b.id==7&&b.enabled)=>app.active_button(7),VK_RETURN if app.call_allowed()&&app.call_buttons().iter().any(|b|b.id==1&&b.enabled)=>app.active_button(1),_=>{}}0},
    WM_CLOSE=>{app.call_end(false);DestroyWindow(hwnd);0},
    WM_NCDESTROY=>{let ours=app.calls.borrow().window==hwnd;if ours{let mut s=app.calls.borrow_mut();s.window=null_mut();s.ui=CallUi::default();}SetWindowLongPtrW(hwnd,GWLP_USERDATA,0);DefWindowProcW(hwnd,msg,wp,lp)},
    _=>DefWindowProcW(hwnd,msg,wp,lp)
 }
}

#[cfg(test)]mod screen_share_tests{use super::*;#[test]fn presentation_payload_exact_ssrc(){assert_eq!(share_payload(r#"{"ufrag":"a","pwd":"b","ssrc":-1}"#),Some(-1));assert_eq!(share_payload(r#"{"ufrag":"a","pwd":"b","ssrc":4294967295}"#),None);assert_eq!(share_payload(r#"{"ssrc":1}"#),None);}#[test]fn stopped_before_late_reply_is_not_finished(){let mut x=ScreenShare::new(1,None);x.stopping=true;x.native_done=true;x.td_pending=true;assert!(!x.finished());x.td_pending=false;x.td_joined=true;assert!(!x.finished());x.td_ending=true;assert!(!x.finished());x.td_ending=false;x.td_joined=false;assert!(x.finished());}}

#[cfg(test)]#[path="calls_window_tests.rs"]mod window_tests;
#[cfg(test)]mod call_ui_tests{
 use super::*;
 #[test]
 #[ignore="requires hidden Windows GUI fixture in a separate process"]
 fn native_controls_hidden(){unsafe{
    let app=crate::create().expect("native main window");app.preferences.set(profiles::Settings{close_to_tray:false,minimize_to_tray:false,build_quiet:false,..app.preferences.get()});
    let (session,_commands,_events)=crate::network::memory_session();let profile=session.profile.clone();app.session.replace(Some(session));
    {let mut m=app.model.borrow_mut();m.ready=true;m.connected=true;m.me=101;m.bot=false;m.demo=false;m.stream=false;m.users.insert(202,"Участник 202".into());}
    let mut room=Room::new(-42);room.id=Some(7);room.mode=1;room.info=json!({"is_joined":true,"can_enable_video":true,"participant_count":1});room.participants.insert(202,json!({"participant_id":{"@type":"messageSenderUser","user_id":202},"order":"1","is_speaking":true}));
    let mut a=Active::new(profile,Target::Room(room),Phase::Connected);a.device_ui.pending=Some(devices_ui::Request::Catalog(3,None));a.share=Some(ScreenShare::new(4,None));app.calls.borrow_mut().call=Some(a);
    let inst=GetModuleHandleW(null());let cls=w!("HadalCallNativeTest");let wc=WNDCLASSW{lpfnWndProc:Some(call_proc),hInstance:inst,lpszClassName:cls,..zeroed()};assert_ne!(RegisterClassW(&wc),0);
    let hwnd=CreateWindowExW(WS_EX_TOOLWINDOW,cls,w!("Hadal · тест"),WS_OVERLAPPEDWINDOW|WS_CLIPCHILDREN,0,0,640,520,app.hwnd,null_mut(),inst,(&*app as *const App).cast());assert!(!hwnd.is_null());assert_eq!(IsWindowVisible(hwnd),0);app.calls.borrow_mut().window=hwnd;assert!(app.create_call_controls(hwnd));app.sync_call_controls(hwnd);
    let label=|id:usize|{let h=GetDlgItem(hwnd,id as i32);let mut buf=[0u16;128];let n=GetWindowTextW(h,buf.as_mut_ptr(),buf.len()as i32);String::from_utf16_lossy(&buf[..n.max(0)as usize])};
    let button=GetDlgItem(hwnd,9);let mut cls_buf=[0u16;32];let n=GetClassNameW(button,cls_buf.as_mut_ptr(),32);assert_eq!(String::from_utf16_lossy(&cls_buf[..n as usize]).to_ascii_lowercase(),"button");assert_eq!(label(9),"Остановить показ");assert_ne!(GetWindowLongPtrW(button,GWL_STYLE)as u32&WS_TABSTOP,0);assert_eq!(windows_sys::Win32::UI::Input::KeyboardAndMouse::IsWindowEnabled(GetDlgItem(hwnd,7)),0);
    let list=GetDlgItem(hwnd,CALL_PARTICIPANTS as i32);assert_eq!(SendMessageW(list,LB_GETCOUNT,0,0),2);SendMessageW(list,LB_SETCURSEL,1,0);SendMessageW(hwnd,WM_COMMAND,CALL_PARTICIPANTS|((LBN_SELCHANGE as usize)<<16),list as isize);
    assert!(matches!(&app.calls.borrow().call.as_ref().unwrap().target,Target::Room(r) if r.focus_owner==Some(202)));assert_eq!(IsWindowVisible(hwnd),0);
    let dc=GetDC(hwnd);let mem=CreateCompatibleDC(dc);let rc=client(hwnd);let bm=CreateCompatibleBitmap(dc,rc.right,rc.bottom);let old=SelectObject(mem,bm);
    for choice in [1,2]{crate::visual_system::refresh(choice);app.render_call(hwnd,mem);assert_eq!(GetPixel(mem,1,1),rgb(view::theme().base));}
    SelectObject(mem,old);DeleteObject(bm);DeleteDC(mem);ReleaseDC(hwnd,dc);crate::visual_system::refresh_current();
    window_tests::verify(&app,hwnd);
    // No StartCapture, device allocation, network or foreground activation.
    assert_ne!(DestroyWindow(hwnd),0);app.calls.borrow_mut().call=None;assert_ne!(DestroyWindow(app.hwnd),0);
 }}
}
