//! Explicit, single bounded live-location session. The OS locator is never
//! constructed before consent. Only the chosen chat receives current fixes;
//! no third-party map request, stored coordinate history, or automatic resume.
use super::*;
use crate::live_location_data::{self as data,Point};
use serde_json::{json,Value};
use std::{sync::{Arc,atomic::{AtomicBool,AtomicU64,Ordering},mpsc::{self,Receiver,TryRecvError}},time::{Instant,Duration}};
use windows::{Devices::Geolocation::{Geolocator,GeolocationAccessStatus,PositionAccuracy},Foundation::{IAsyncOperation,AsyncStatus,TimeSpan},Win32::System::WinRT::{RoInitialize,RoUninitialize,RO_INIT_MULTITHREADED,RO_INIT_SINGLETHREADED}};
pub const TIMER:usize=crate::timer_ids::LIVE_LOCATION;
static SERIAL:AtomicU64=AtomicU64::new(1);
struct Access{op:IAsyncOperation<GeolocationAccessStatus>,_since:Instant}
impl Drop for Access{fn drop(&mut self){let _=self.op.Cancel();unsafe{RoUninitialize();}}}
struct Sensor{stop:Arc<AtomicBool>,recv:Receiver<Result<Point,String>>}
impl Drop for Sensor{fn drop(&mut self){self.stop.store(true,Ordering::Release);}}
fn get_fix(locator:&Geolocator,stop:&AtomicBool)->Result<Point,String>{
    let op=locator.GetGeopositionAsyncWithAgeAndTimeout(TimeSpan{Duration:5*10_000_000},TimeSpan{Duration:20*10_000_000}).map_err(|_|"Windows не смогла получить геопозицию.")?;
    let began=Instant::now();
    loop{
        if stop.load(Ordering::Acquire)||began.elapsed()>Duration::from_secs(25){let _=op.Cancel();return Err("Получение геопозиции прекращено.".into())}
        match op.Status(){
            Ok(AsyncStatus::Completed)=>break,Ok(AsyncStatus::Started)=>std::thread::sleep(Duration::from_millis(150)),
            _=>return Err("Служба геопозиции Windows недоступна или не разрешена.".into())
        }
    }
    let coords=op.GetResults().and_then(|v|v.Coordinate()).map_err(|_|"Windows не вернула координаты.")?;
    let timestamp=coords.Timestamp().map_err(|_|"Нет времени фиксации координат.")?.UniversalTime;
    let unix=timestamp/10_000_000-11_644_473_600;
    let now=date_ui::now();
    if unix<=0||now.saturating_sub(unix)>60||unix>now+10{return Err("Windows вернула устаревшую геопозицию.".into())}
    let pos=coords.Point().and_then(|p|p.Position()).map_err(|_|"Нет геопозиции.")?;
    let accuracy=coords.Accuracy().map_err(|_|"Нет оценки точности.")?;
    Point::new(pos.Latitude,pos.Longitude,accuracy).ok_or("Некорректные координаты или точность Windows.".into())
}
impl Sensor{
    fn start()->Result<Self,String>{
        let stop=Arc::new(AtomicBool::new(false));let flag=stop.clone();let (tx,recv)=mpsc::sync_channel(1);
        std::thread::Builder::new().name("Hadal live location".into()).spawn(move||{
            let run=||->Result<(),String>{
                unsafe{RoInitialize(RO_INIT_MULTITHREADED).map_err(|_|"Не удалось включить Windows Location.")?;}
                struct Com;impl Drop for Com{fn drop(&mut self){unsafe{RoUninitialize();}}}let _com=Com;
                let locator=Geolocator::new().map_err(|_|"Геолокация Windows недоступна.")?;
                locator.SetDesiredAccuracy(PositionAccuracy::High).map_err(|_|"Windows не поддерживает требуемую точность.")?;
                while !flag.load(Ordering::Acquire){
                    let point=get_fix(&locator,&flag)?;
                    if flag.load(Ordering::Acquire){break}
                    match tx.try_send(Ok(point)){Ok(())|Err(mpsc::TrySendError::Full(_))=>{},Err(mpsc::TrySendError::Disconnected(_))=>break}
                    for _ in 0..120{if flag.load(Ordering::Acquire){return Ok(())}std::thread::sleep(Duration::from_millis(250));}
                }Ok(())
            };
            if let Err(e)=run(){if !flag.load(Ordering::Acquire){let _=tx.try_send(Err(e));}}
        }).map_err(|_|"Не удалось запустить службу геопозиции.")?;
        Ok(Self{stop,recv})
    }
}
struct Share{
    profile:profiles::Profile,chat:i64,topic:i32,token:u64,period:i32,
    access:Option<Access>,sensor:Option<Sensor>,first:bool,confirming:bool,
    sent:bool,temp_id:i64,id:i64,early:Option<(i64,Option<i64>)>,stop:bool,inflight:bool,deadline:Instant,next_stop:Instant,started:Instant,
}
#[derive(Default)]
pub struct State{share:Option<Share>,notice:String}
impl App{
    fn location_permitted(&self,chat:i64,topic:i32,profile:&profiles::Profile)->bool{
        if self.locked.get()||self.profile().as_ref()!=Some(profile)||self.current_topic()!=topic{return false}
        let m=self.model.borrow();
        m.ready&&m.connected&&!m.bot&&!m.demo&&!m.stream&&m.current_id()==Some(chat)&&m.may_send(m.active)
            &&m.selected().is_some_and(|c|!c.private&&c.real.as_ref().is_some_and(|d|matches!(d.kind.as_str(),"private"|"group"|"saved")))
            && !matches!(self.ui.borrow().send_mode,crate::text_data::SendMode::At(_))
    }
    pub fn live_location_active(&self)->bool{self.live_location.borrow().share.is_some()}
    pub fn live_location_owns(&self,chat:i64,id:i64)->bool{
        self.live_location.borrow().share.as_ref().is_some_and(|s|s.chat==chat&&s.id==id&&id>0)
    }
    pub fn live_location_label(&self)->String{
        let state=self.live_location.borrow();let Some(s)=state.share.as_ref()else{return state.notice.clone()};
        if s.stop{"Прекращаю передачу · ожидаю Telegram".into()}
        else if !s.sent{"Геопозиция · ожидание разрешения/координат".into()}
        else if s.id==0{"Геопозиция · ожидаю подтверждения".into()}
        else{
            let seconds=s.deadline.saturating_duration_since(Instant::now()).as_secs();
            format!("Живая геопозиция · {}:{:02} · {} — стоп (или меню)",seconds/60,seconds%60,self.shortcut_label(crate::hotkey_data::Action::LocationStop))
        }
    }
    unsafe fn location_title(&self){
        let status=self.live_location_label();
        let caption=if status.is_empty()||self.locked.get(){"Hadal".into()}else{format!("Hadal · {status}")};
        SetWindowTextW(self.hwnd,accounts::wide(&caption).as_ptr());
    }
    pub unsafe fn share_live_location(&self){
        if self.live_location_active(){self.live_location_stop();return}
        let (chat,topic,title,profile)={let m=self.model.borrow();let Some(chat)=m.current_id()else{return};
            (chat,self.current_topic(),m.selected().map(|c|c.name.clone()).unwrap_or_default(),self.profile())};
        let Some(profile)=profile else{return};
        if !self.location_permitted(chat,topic,&profile){self.alert("Живая геопозиция недоступна в этом чате или режиме.");return}
        let g=self.geo.get();self.busy.set(true);
        let n=popup::show(self.hwnd,&[(1,"15 минут".into()),(2,"1 час".into()),(3,"8 часов".into())],g.s(g.side+50),g.s(g.h-BOTTOM-100));
        self.busy.set(self.locked.get());
        let period=match n{1=>900,2=>3600,3=>28800,_=>return};
        let report=format!("Получатель: {title}\nРазрешить Hadal запросить местоположение Windows? После отдельного подтверждения координаты будут обновляться в этом чате примерно каждые 30 секунд в течение {} минут. Можно остановить через меню вложений или кликом по своему сообщению. Назначенное сочетание: {}. При выходе, блокировке и ошибке передача прекращается. Геопозиция не записывается в локальный журнал.",period/60,self.shortcut_label(crate::hotkey_data::Action::LocationStop));
        if !self.approve("Поделиться живой геопозицией?",&report,"Запросить разрешение")||!self.location_permitted(chat,topic,&profile){return}
        // RequestAccessAsync must be called from this foreground UI thread.
        if RoInitialize(RO_INIT_SINGLETHREADED).is_err(){self.alert("Windows Location недоступна в этом сеансе.");return}
        let op=match Geolocator::RequestAccessAsync(){Ok(v)=>v,Err(_)=>{RoUninitialize();self.alert("Windows не разрешила запрос местоположения. Проверь параметры конфиденциальности.");return}};
        let now=Instant::now();let token=SERIAL.fetch_add(1,Ordering::Relaxed)%((i32::MAX as u64)-1)+1;
        self.live_location.borrow_mut().share=Some(Share{profile,chat,topic,token,period,access:Some(Access{op,_since:now}),sensor:None,first:true,confirming:false,
            sent:false,temp_id:0,id:0,early:None,stop:false,inflight:false,deadline:now+Duration::from_secs(120),next_stop:now,started:now});
        self.live_location.borrow_mut().notice.clear();SetTimer(self.hwnd,TIMER,500,None);self.location_title();
    }
    unsafe fn location_finish(&self,notice:&str){
        self.live_location.borrow_mut().share.take();self.live_location.borrow_mut().notice=notice.into();KillTimer(self.hwnd,TIMER);self.location_title();self.redraw();
    }
    pub unsafe fn live_location_stop(&self){
        let mut state=self.live_location.borrow_mut();
        let Some(s)=state.share.as_mut()else{return};
        s.stop=true;s.sensor.take();s.access.take();s.next_stop=Instant::now();s.inflight=false;
        if !s.sent{drop(state);self.location_finish("Геопозиция остановлена");return}
        drop(state);self.location_title();SetTimer(self.hwnd,TIMER,500,None);
        self.live_location_tick();
    }
    pub fn live_location_retire(&self){
        // Windows sensor and permission operation stop before TDLib is retired.
        // Network cleanup owns pending/final IDs and independently closes them.
        unsafe{self.live_location_stop();self.live_location.borrow_mut().share.take();KillTimer(self.hwnd,TIMER);self.live_location.borrow_mut().notice.clear();self.location_title();}
    }
    unsafe fn first_fix(&self,point:Point,token:u64){
        let (chat,topic,period,profile)={let s=self.live_location.borrow();let Some(s)=s.share.as_ref().filter(|s|s.token==token&&!s.stop)else{return};
            (s.chat,s.topic,s.period,s.profile.clone())};
        if !self.location_permitted(chat,topic,&profile){self.location_finish("Геопозиция отменена: чат или аккаунт изменился");return}
        let name=self.model.borrow().selected().map(|c|c.name.clone()).unwrap_or_default();
        let captured=Instant::now();
        let accuracy=if point.accuracy>0.{format!("±{:.0} м",point.accuracy)}else{"неизвестна".into()};
        let detail=format!("{name}\n{:.6}, {:.6}\nТочность Windows: {accuracy}. Передать реальные координаты и включить обновления на {} минут?",point.latitude,point.longitude,period/60);
        if !self.approve("Отправить текущую геопозицию?",&detail,"Начать передачу")||!self.location_permitted(chat,topic,&profile)
            ||captured.elapsed()>Duration::from_secs(60)||!self.live_location.borrow().share.as_ref().is_some_and(|s|s.token==token&&!s.stop){
            self.location_finish("Геопозиция отменена");return
        }
        let Some(location)=point.payload(period)else{self.location_finish("Некорректная геопозиция");return};
        let seq={let mut b=self.book.borrow_mut();match b.allocate(chat,None,""){Ok(n)=>{b.set_topic(n,topic);n},Err(e)=>{drop(b);self.location_finish("Не удалось отправить геопозицию");self.alert(&e);return}}};
        let mut req=json!({"@type":"sendMessage","chat_id":chat,"options":{"@type":"messageSendOptions","allow_paid_broadcast":false,"paid_message_star_count":0,"sending_id":token as i32},
            "input_message_content":{"@type":"inputMessageLiveLocation","location":location},
            "@extra":{"op":"send","seq":seq,"chat":chat,"sticker":true,"live_location_token":token}});
        self.bind_topic(&mut req);if let Some(reply)=self.ui.borrow().reply{self.bind_reply(&mut req,reply);}
        self.apply_send_mode(&mut req);
        if !self.send_mode_valid()||!self.send(req){self.book.borrow_mut().cancel(seq);self.location_finish("Не удалось отправить геопозицию");return}
        if let Some(s)=self.live_location.borrow_mut().share.as_mut(){s.sent=true;s.first=false;s.confirming=false;s.deadline=Instant::now()+Duration::from_secs(period as u64);s.started=Instant::now();}
        self.ui.borrow_mut().reply=None;self.refresh_ui();self.location_title();
    }
    pub unsafe fn live_location_tick(&self){
        let now=Instant::now();
        let mut state=self.live_location.borrow_mut();
        let Some(s)=state.share.as_mut()else{KillTimer(self.hwnd,TIMER);return};
        if self.locked.get()||self.profile().as_ref()!=Some(&s.profile)||self.model.borrow().stream||now>=s.deadline{
            s.stop=true;s.sensor.take();s.access.take();
        }
        if s.sent&&!s.stop&&(!self.model.borrow().connected||(s.inflight&&now.duration_since(s.started)>Duration::from_secs(30))){
            s.stop=true;s.sensor.take();s.access.take();
        }
        if s.stop{
            if !s.sent{drop(state);self.location_finish("Геопозиция остановлена");return}
            if now>=s.deadline{drop(state);self.location_finish("Срок геопозиции истёк");return}
            if (s.id>0||s.temp_id>0)&&now>=s.next_stop{
                s.next_stop=now+Duration::from_secs(8);let req=if s.id>0{data::edit(s.chat,s.id,None,"live_stop",s.token)}else{data::cancel_pending(s.chat,s.temp_id,s.token)};
                drop(state);let _=self.send(req);self.location_title();return
            }
            drop(state);self.location_title();return
        }
        if s.confirming||!s.sent&&self.busy.get(){return}
        if !s.sent&&!self.location_permitted(s.chat,s.topic,&s.profile){
            drop(state);self.location_finish("Геопозиция отменена: чат или аккаунт изменился");return
        }
        if let Some(access)=s.access.as_ref(){
            let status=access.op.Status();let allowed=matches!(status,Ok(AsyncStatus::Completed))&&access.op.GetResults().is_ok_and(|a|a==GeolocationAccessStatus::Allowed);
            if matches!(status,Ok(AsyncStatus::Started))&&now.duration_since(access._since)<Duration::from_secs(60){return}
            s.access.take();
            if !allowed{drop(state);self.location_finish("Windows не дала разрешение на геопозицию");self.alert("Windows не разрешила доступ к геопозиции. Проверь «Конфиденциальность → Местоположение» в Windows.");return}
            match Sensor::start(){Ok(sensor)=>s.sensor=Some(sensor),Err(e)=>{drop(state);self.location_finish("Служба геопозиции недоступна");self.alert(&e);return}}
        }
        let event=s.sensor.as_ref().map(|sensor|sensor.recv.try_recv());
        match event{
            Some(Ok(Ok(point))) if s.first=>{
                s.confirming=true;let token=s.token;drop(state);self.first_fix(point,token);return
            }
            Some(Ok(Ok(point))) if s.id>0&&!s.inflight=>{
                let req=point.payload(s.period).map(|p|data::edit(s.chat,s.id,Some(p),"live_update",s.token));s.inflight=true;s.started=now;
                drop(state);
                if !req.is_some_and(|r|self.send(r)){self.live_location_stop();}
            }
            Some(Ok(Err(_)))|Some(Err(TryRecvError::Disconnected))=>{drop(state);self.live_location_stop();return}
            _=>{if s.sent&&s.id==0&&now.duration_since(s.started)>Duration::from_secs(45){s.stop=true;s.sensor.take();s.access.take();}drop(state);}
        }
        self.location_title();
    }
    /// Called before generic message handling. TDLib acceptance and the final
    /// server message ID are separate events (never edit the temporary ID).
    pub unsafe fn live_location_event(&self,v:&Value){
        let ty=v["@type"].as_str().unwrap_or_default();let ex=&v["@extra"];
        let mut state=self.live_location.borrow_mut();let Some(s)=state.share.as_mut()else{return};
        let mut finish=None;
        if ex["live_location_token"].as_u64()==Some(s.token){
            if ty=="error"{finish=Some("Telegram не разрешил передачу");}
            else if ty=="message"{
                if let Some((chat,id))=data::message_key(v).filter(|k|k.0==s.chat){
                    let _=chat;
                    if v["sending_state"]["@type"]=="messageSendingStatePending"&&s.id==0{
                        if let Some((old,final_id))=s.early.take().filter(|(old,_)|*old==id){let _=old;if let Some(id)=final_id{s.id=id;}else{finish=Some("Telegram не отправил геопозицию");}}
                        else{s.temp_id=id;}
                    }else if v["sending_state"].is_null(){s.id=id;s.temp_id=0;}
                    let exp=data::number(&v["content"]["expires_in"]);
                    if exp>0{s.deadline=s.deadline.min(Instant::now()+Duration::from_secs(exp as u64));}
                }
            }
        }
        if ty=="updateNewMessage"&&s.sent&&s.id==0{
            let msg=&v["message"];
            if data::number(&msg["sending_state"]["sending_id"])==s.token as i64&&msg["sending_state"]["@type"]=="messageSendingStatePending"{
                if let Some((chat,id))=data::message_key(msg).filter(|k|k.0==s.chat){let _=chat;s.temp_id=id;}
            }
        }
        if matches!(ty,"updateMessageSendSucceeded"|"updateMessageSendFailed"){
            let msg=&v["message"];
            if data::number(&msg["chat_id"])==s.chat&&s.temp_id!=0&&data::number(&v["old_message_id"])==s.temp_id{
                if ty=="updateMessageSendFailed"{finish=Some("Telegram не отправил геопозицию");}
                else if let Some((_,id))=data::message_key(msg){s.id=id;s.temp_id=0;let exp=data::number(&msg["content"]["expires_in"]);if exp>0{s.deadline=s.deadline.min(Instant::now()+Duration::from_secs(exp as u64));}}
            }else if s.sent&&s.id==0&&data::number(&msg["chat_id"])==s.chat&&msg["content"]["@type"]=="messageLiveLocation"{
                // Bind only if the direct response later provides this exact old ID.
                s.early=Some((data::number(&v["old_message_id"]),if ty=="updateMessageSendSucceeded"{data::message_key(msg).map(|k|k.1)}else{None}));
            }
        }
        if data::number(&v["chat_id"])==s.chat&&ty=="updateMessageContent"&&data::number(&v["message_id"])==s.id&&s.id>0{
            if v["new_content"]["@type"]!="messageLiveLocation"||data::number(&v["new_content"]["expires_in"])==0{finish=Some("Геопозиция остановлена в Telegram");}
        }
        if ex["token"].as_u64()==Some(s.token)&&data::number(&ex["chat"])==s.chat&&data::number(&ex["id"])==s.id&&s.id>0{
            match ex["op"].as_str(){
                Some("live_update")=>{s.inflight=false;if ty=="error"{s.stop=true;s.sensor.take();s.next_stop=Instant::now();}},
                Some("live_stop") if ty=="message"&&data::stopped_message(v,(s.chat,s.id))=>finish=Some("Геопозиция остановлена"),
                _=>{}
            }
        }
        if ty=="updateDeleteMessages"&&data::number(&v["chat_id"])==s.chat&&v["is_permanent"]==true&&v["from_cache"]!=true&&v["message_ids"].as_array().is_some_and(|a|a.iter().any(|id|data::number(id)==s.id||(s.id==0&&s.temp_id>0&&data::number(id)==s.temp_id))){finish=Some("Сообщение геопозиции удалено");}
        // Revoke later membership/protection from this chat before next fix.
        if data::number(&v["chat_id"])==s.chat&&ty=="updateChatHasProtectedContent"&&v["has_protected_content"]!=false{s.stop=true;s.sensor.take();s.next_stop=Instant::now();}
        let stop_now=s.stop&&(s.id>0||s.temp_id>0);
        drop(state);
        if let Some(notice)=finish{self.location_finish(notice);}
        else if stop_now{self.live_location_tick();}
        else{self.location_title();}
    }
}
