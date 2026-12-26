//! Optional, isolated notification workers. No commands from the foreground
//! model, downloads, read acknowledgements, send actions or chat bodies cross
//! this boundary. A profile must be explicitly opted in while authenticated.
use super::*;
use crate::{notice_data::{self,Decision,Prefs,Rules,Target,Topic},profiles::Profile};
use serde_json::{json,Value};
use std::{collections::{BTreeMap,BTreeSet,VecDeque},sync::{Arc,Mutex,OnceLock,Weak,atomic::{AtomicBool,Ordering}},thread::{self,JoinHandle},time::{Duration,Instant}};
pub const TIMER:usize=crate::timer_ids::BACKGROUND_NOTICE;
const MAX_WORKERS:usize=2;
const MAX_ROWS:usize=128;
type Key=(i64,i64);

// The foreground and background clients share this process-local DB lease.
// In particular an explicit profile switch never opens the same DB before
// TDLib's close/drain and destructor have completed in the old worker.
pub(crate) fn db_lease(id:&str)->Arc<Mutex<()>>{
    static LEASES:OnceLock<Mutex<BTreeMap<String,Weak<Mutex<()>>>>>=OnceLock::new();
    let mut map=LEASES.get_or_init(Default::default).lock().unwrap_or_else(|e|e.into_inner());
    map.retain(|_,v|v.strong_count()>0);
    if let Some(v)=map.get(id).and_then(Weak::upgrade){return v}
    let v=Arc::new(Mutex::new(()));map.insert(id.to_owned(),Arc::downgrade(&v));v
}

#[derive(Clone,Debug,PartialEq,Eq)]
pub struct Consent{pub me:i64,pub prefs:Prefs}
impl Consent{
    pub fn parse(v:&Value)->Option<Self>{if v["version"]!=1||v["enabled"]!=true||!v["prefs"].is_object(){return None}let me=v["me"].as_i64().filter(|n|*n>0)?;Some(Self{me,prefs:Prefs::parse(&v["prefs"])})}
    pub fn value(&self)->Value{json!({"version":1,"enabled":true,"me":self.me,"prefs":self.prefs.value()})}
}
#[derive(Clone,Copy,Debug,PartialEq,Eq)]
enum Status{Starting,Online,Offline,Paused,NeedsLogin,Failed}
impl Default for Status{fn default()->Self{Self::Starting}}
#[derive(Default,Clone,PartialEq,Eq)]
struct Report{status:Status,unread:Option<u32>,eligible:BTreeSet<Key>}
#[derive(Clone)]
struct Candidate{target:Target,settings:i64,silent:bool,at:Instant,popup:bool}
#[derive(Default)]
struct Feed{rules:Rules,seen:VecDeque<Key>,rows:BTreeMap<Key,Candidate>,requests:BTreeMap<String,Instant>,snapshot:bool}
impl Feed{
    fn remember(&mut self,key:Key)->bool{if key.0<=0||key.1<=0||self.seen.contains(&key){return false}self.seen.push_back(key);while self.seen.len()>2048{self.seen.pop_front();}true}
    fn remove(&mut self,mut f:impl FnMut(Key,&Candidate)->bool){self.rows.retain(|k,v|!f(*k,v));}
    fn event(&mut self,v:&Value,prefs:&Prefs,minute:u16,now:Instant,identified:bool){
        if self.rules.background_cache_full(){self.rules=Rules::default();self.requests.clear();}
        self.rules.event(v,now);
        match v["@type"].as_str().unwrap_or_default(){
            "updateActiveNotifications"=>{
                let Some(groups)=v["groups"].as_array()else{return};
                let mut active=BTreeSet::new();
                for g in groups{let group=live::number(&g["id"]);for n in g["notifications"].as_array().into_iter().flatten(){let key=(group,live::number(&n["id"]));active.insert(key);self.remember(key);}}
                self.remove(|key,_|!active.contains(&key));self.snapshot=true;
            }
            "updateNotificationGroup"=>{
                let group=live::number(&v["notification_group_id"]);let chat=live::number(&v["chat_id"]);let settings=live::number(&v["notification_settings_chat_id"]);
                self.remove(|(g,id),_|g==group&&(v["total_count"]==0||v["removed_notification_ids"].as_array().is_some_and(|xs|xs.iter().any(|x|live::number(x)==id))));
                for n in v["added_notifications"].as_array().into_iter().flatten(){
                    let key=(group,live::number(&n["id"]));
                    if !self.remember(key)||!self.snapshot||!identified||settings==0||chat==0||live::number(&n["date"])<=0{continue}
                    let ty=&n["type"];let target=match ty["@type"].as_str(){
                        Some("notificationTypeNewMessage")=>Target::event_identity(&ty["message"],chat),
                        // Push-only updates have no authoritative topic. No
                        // popup without the full notification identity; the
                        // unmuted counter still comes from TDLib.
                        Some("notificationTypeNewCall") if live::number(&ty["call_id"])>0=>Some(Target{chat,message:-live::number(&ty["call_id"]),topic:Topic::Main}),
                        Some("notificationTypeNewSecretChat") if crate::secret_data::is_secret(chat)=>Some(Target{chat,message:-key.1,topic:Topic::Main}),
                        _=>None,
                    };let Some(target)=target else{continue};
                    let silent=n["is_silent"]==true;let delivery=prefs.delivery(chat,silent,minute,false);
                    // Never promote an event received during quiet hours or
                    // while its chat is locally disabled into a later popup.
                    if delivery.popup.is_none(){continue}
                    if self.rows.len()>=MAX_ROWS{if let Some(old)=self.rows.iter().min_by_key(|(_,r)|r.at).map(|(k,_)|*k){self.rows.remove(&old);}}
                    self.rows.insert(key,Candidate{target,settings,silent,at:now,popup:true});
                }
            }
            "updateChatReadInbox"=>{let chat=live::number(&v["chat_id"]);let id=live::number(&v["last_read_inbox_message_id"]);self.remove(|_,r|r.target.chat==chat&&r.target.topic==Topic::Main&&r.target.message>0&&r.target.message<=id);}
            "updateForumTopic"=>{let chat=live::number(&v["chat_id"]);let topic=live::number(&v["forum_topic_id"]);let id=live::number(&v["last_read_inbox_message_id"]);self.remove(|_,r|r.target.chat==chat&&matches!(r.target.topic,Topic::Forum(t) if i64::from(t)==topic)&&r.target.message>0&&r.target.message<=id);}
            "updateDeleteMessages"=>{let chat=live::number(&v["chat_id"]);self.remove(|_,r|r.target.chat==chat&&v["message_ids"].as_array().is_some_and(|xs|xs.iter().any(|x|live::number(x)==r.target.message)));}
            "updateNotification"=>{let key=(live::number(&v["notification_group_id"]),live::number(&v["notification"]["id"]));self.remove(|k,_|k==key);}
            _=>{}
        }
    }
    fn reconcile(&mut self,prefs:&Prefs,minute:u16,now:Instant,mut send:impl FnMut(Value))->BTreeSet<Key>{
        let mut accepted=BTreeSet::new();let mut remove=vec![];let mut pending=vec![];
        for (key,row) in &self.rows{
            if !row.popup||prefs.delivery(row.target.chat,row.silent,minute,false).popup.is_none(){remove.push(*key);continue}
            match self.rules.decision(row.target,row.settings,false,now){
                Decision::Allow{..}=>{accepted.insert(*key);}
                Decision::Deny=>remove.push(*key),
                Decision::Pending if now.saturating_duration_since(row.at)<Duration::from_secs(60)=>pending.extend(self.rules.requests(row.target,row.settings)),
                Decision::Pending=>remove.push(*key),
            }
        }
        for k in remove{self.rows.remove(&k);}
        self.requests.retain(|_,at|now.saturating_duration_since(*at)<Duration::from_secs(8));
        for req in pending{let k=req.to_string();if self.requests.len()<32&&!self.requests.contains_key(&k){self.requests.insert(k,now);send(req);}}
        accepted
    }
}
fn local_minute() -> u16 {
    unsafe {
        let mut t: SYSTEMTIME = zeroed();
        GetLocalTime(&mut t);
        crate::notice_data::week_minute(t.wDayOfWeek, t.wHour, t.wMinute)
    }
}
fn metadata_request(v:&Value)->bool{matches!(v["@type"].as_str(),Some("getChat"|"getBasicGroup"|"getSupergroup"|"getForumTopic"|"getScopeNotificationSettings"))}
fn option(n:i64)->Value{json!({"@type":"setOption","name":"notification_group_count_max","value":{"@type":"optionValueInteger","value":n}})}
fn worker(profile:&Profile,consent:&Consent,cancel:&AtomicBool,report:&Mutex<Report>)->Result<Status,String>{
    let lease=db_lease(&profile.id);
    let _guard=loop{if cancel.load(Ordering::Acquire){return Ok(Status::Paused)}match lease.try_lock(){Ok(g)=>break g,Err(std::sync::TryLockError::Poisoned(e))=>break e.into_inner(),_=>{}}thread::sleep(Duration::from_millis(50));};
    if cancel.load(Ordering::Acquire){return Ok(Status::Paused)}
    let client=td::Client::open(&std::env::current_exe().map_err(|_|"Нет пути к приложению")?.with_file_name("tdjson.dll"))?;
    client.send(&json!({"@type":"getAuthorizationState"}));
    let mut initialized=false;let mut identified=false;let mut closed=false;let mut feed=Feed::default();let mut current=Report::default();let mut last=Instant::now();let mut initial_unread=None;let mut connection_ready=false;
    let result=(||->Result<Status,String>{
        while !cancel.load(Ordering::Acquire){
            let mut changed=false;
            if let Some(mut v)=client.receive(0.20){
                let ty=v["@type"].as_str().unwrap_or_default();
                let auth=if ty=="updateAuthorizationState"{v["authorization_state"]["@type"].as_str().unwrap_or_default()}else{ty};
                match auth{
                    "authorizationStateWaitTdlibParameters" if !initialized=>{config::init(&client,profiles::directories(profile)?,profiles::database_key(profile)?,true)?;initialized=true;}
                    "authorizationStateReady" if !identified=>{client.send(&json!({"@type":"getMe","@extra":"background_me"}));}
                    "authorizationStateClosed"=>{closed=true;config::clear_value(&mut v);return Ok(Status::NeedsLogin)}
                    a if a.starts_with("authorizationState")&&!matches!(a,"authorizationStateWaitTdlibParameters"|"authorizationStateReady")=>{config::clear_value(&mut v);return Ok(Status::NeedsLogin)}
                    _=>{}
                }
                if v["@extra"]=="init"&&ty=="error"{return Ok(Status::Failed)}
                if v["@extra"]=="background_me"{
                    if ty!="user"||live::number(&v["id"])!=consent.me||v["type"]["@type"]!="userTypeRegular"{config::clear_value(&mut v);return Ok(Status::NeedsLogin)}
                    if !identified{identified=true;current.status=if connection_ready{Status::Online}else{Status::Offline};current.unread=initial_unread;client.send(&json!({"@type":"setOption","name":"online","value":{"@type":"optionValueBoolean","value":false}}));client.send(&option(if consent.prefs.active()&&!consent.prefs.stream{10}else{0}));for s in notice_data::Scope::ALL{client.send(&notice_data::scope_request(s));}changed=true;}
                }
                if ty=="updateConnectionState"{connection_ready=v["state"]["@type"]=="connectionStateReady";if identified{current.status=if connection_ready{Status::Online}else{Status::Offline};changed=true;}}
                if let Some(n)=notice_data::tray_count(&v){initial_unread=Some(n);if identified{current.unread=Some(n);changed=true;}}
                let now=Instant::now();feed.event(&v,&consent.prefs,local_minute(),now,identified);config::clear_value(&mut v);
                if identified&&!feed.rows.is_empty(){changed=true;}
            }
            // Never flood the HWND with per-message JSON or block TDLib on UI.
            if changed||last.elapsed()>=Duration::from_secs(1){
                current.eligible=if identified{feed.reconcile(&consent.prefs,local_minute(),Instant::now(),|v|{if metadata_request(&v){client.send(&v)}})}else{BTreeSet::new()};
                *report.lock().unwrap_or_else(|e|e.into_inner())=current.clone();last=Instant::now();
            }
        }
        Ok(Status::Paused)
    })();
    if !closed{client.send(&option(0));client.send(&json!({"@type":"close"}));let until=Instant::now()+Duration::from_secs(8);while Instant::now()<until{if let Some(mut v)=client.receive(0.15){let end=v["authorization_state"]["@type"]=="authorizationStateClosed"||v["@type"]=="authorizationStateClosed";config::clear_value(&mut v);if end{break}}}}
    result
}
struct Slot{profile:Profile,consent:Consent,cancel:Arc<AtomicBool>,report:Arc<Mutex<Report>>,thread:Option<JoinHandle<()>>,last:Report,seen:VecDeque<Key>,toast:Option<(String,BTreeSet<Key>)>,popup:Option<Instant>}
impl Slot{
    fn start(profile:Profile,consent:Consent)->Self{let cancel=Arc::new(AtomicBool::new(false));let report=Arc::new(Mutex::new(Report::default()));let (p,c,stop,out)=(profile.clone(),consent.clone(),cancel.clone(),report.clone());
        let thread=thread::Builder::new().name("hadal-background-notice".into()).spawn(move||{let status=worker(&p,&c,&stop,&out).unwrap_or(Status::Failed);*out.lock().unwrap_or_else(|e|e.into_inner())=Report{status,..Default::default()};}).ok();
        if thread.is_none(){report.lock().unwrap_or_else(|e|e.into_inner()).status=Status::Failed;}
        Self{profile,consent,cancel,report,thread,last:Report::default(),seen:VecDeque::new(),toast:None,popup:None}
    }
    fn stop(&mut self){self.cancel.store(true,Ordering::Release);if let Some((token,_))=self.toast.take(){crate::toast_native::remove(&token);}}
}
#[derive(Default)]
pub struct State{slots:Vec<Slot>,retired:Vec<JoinHandle<()>>,pub opted:bool,pub cached:Option<Consent>,pub loaded_profile:Option<String>,waiting:bool}
impl State{
    fn stop(&mut self){self.waiting=false;for mut s in self.slots.drain(..){s.stop();if let Some(t)=s.thread.take(){self.retired.push(t);}}self.reap();}
    fn reap(&mut self){let mut pending=vec![];for t in self.retired.drain(..){if t.is_finished(){let _=t.join();}else{pending.push(t)}}self.retired=pending;}
    pub fn running(&self)->bool{!self.slots.is_empty()}
    pub fn count(&self)->u32{self.slots.iter().filter_map(|s|s.last.unread).fold(0,u32::saturating_add)}
    pub fn counts(&self)->Vec<(Profile,String)>{self.slots.iter().map(|s|(s.profile.clone(),match s.last.status{Status::Starting=>"Фоновое подключение…".into(),Status::Online=>format!("Фоновые уведомления · {} непрочитанных без mute",s.last.unread.map(|n|n.to_string()).unwrap_or("…".into())),Status::Offline=>"Фоновый аккаунт · нет сети".into(),Status::Paused=>"Фоновые уведомления приостановлены".into(),Status::NeedsLogin=>"Фон · требуется повторный вход".into(),Status::Failed=>"Фон · ошибка подключения".into()})).collect()}
}
impl App{
    fn background_allowed(&self)->bool{let Ok(m)=self.model.try_borrow()else{return false};let Ok(r)=self.resume.try_borrow()else{return false};!self.locked.get()&&!self.banner.session_locked.get()&&!m.stream&&!m.demo&&m.ready&&r.loaded&&!self.account_ui.worker_failed.get()&&self.profile().is_some()}
    pub(crate) unsafe fn background_stop(&self){self.background.borrow_mut().stop();KillTimer(self.hwnd,TIMER);}
    pub(crate) fn background_join(&self){let mut s=self.background.borrow_mut();s.stop();for h in s.retired.drain(..){let _=h.join();}}
    pub(crate) fn background_count(&self)->u32{if !self.background_allowed(){return 0}self.background.borrow().count()}
    pub(crate) fn background_rows(&self)->Vec<(Profile,String)>{if !self.background_allowed(){return vec![]}self.background.borrow().counts()}
    pub(crate) unsafe fn background_sync(&self){
        let Some(p)=self.profile()else{self.background_stop();return};
        let me=self.model.borrow().me;
        let prefs=self.resume.borrow().notices.clone();
        let mut state=self.background.borrow_mut();
        if !self.background_allowed(){state.stop();KillTimer(self.hwnd,TIMER);return}
        if state.loaded_profile.as_ref()!=Some(&p.id){state.stop();state.loaded_profile=Some(p.id.clone());state.cached=profiles::background_notice(&p,None).ok().and_then(|v|Consent::parse(&v)).filter(|c|c.me==me);state.opted=state.cached.is_some();}
        if state.opted&&!p.bot&&me>0{let c=Consent{me,prefs};if state.cached.as_ref()!=Some(&c){if profiles::background_notice(&p,Some(&Value::Null)).is_ok()&&profiles::background_notice(&p,Some(&c.value())).is_ok(){state.cached=Some(c);}else{state.opted=false;state.cached=None;}}}
        let mut wanted=vec![];for other in profiles::list().unwrap_or_default(){if other.bot||other.id==p.id{continue}if let Ok(v)=profiles::background_notice(&other,None){if let Some(c)=Consent::parse(&v).filter(|c|c.prefs.active()&&!c.prefs.stream){wanted.push((other,c));}}if wanted.len()>=MAX_WORKERS{break}}
        let mut old=std::mem::take(&mut state.slots);let mut additions=vec![];for (p,c) in wanted{if let Some(i)=old.iter().position(|s|s.profile==p&&s.consent==c){state.slots.push(old.remove(i));}else{additions.push((p,c));}}for mut s in old{s.stop();if let Some(t)=s.thread.take(){state.retired.push(t);}}state.reap();
        state.waiting=!additions.is_empty()&&!state.retired.is_empty();
        if !state.waiting{for (p,c) in additions{state.slots.push(Slot::start(p,c));}}
        if state.running()||state.waiting{SetTimer(self.hwnd,TIMER,1000,None);}else{KillTimer(self.hwnd,TIMER);}
    }
    pub(crate) fn background_suspend_consent(&self)->Result<bool,String>{
        let mut s=self.background.borrow_mut();if !s.opted{return Ok(false)}
        let p=self.profile().ok_or("Нет профиля")?;
        profiles::background_notice(&p,Some(&Value::Null))?;s.opted=false;s.cached=None;Ok(true)
    }
    pub(crate) fn background_restore_consent(&self)->Result<(),String>{
        let p=self.profile().ok_or("Нет профиля")?;let me=self.model.borrow().me;
        if me<=0{return Err("Нет подтверждённого аккаунта".into())}
        let c=Consent{me,prefs:self.resume.borrow().notices.clone()};profiles::background_notice(&p,Some(&c.value()))?;
        let mut s=self.background.borrow_mut();s.opted=true;s.cached=Some(c);Ok(())
    }
    pub(crate) unsafe fn background_toggle(&self){
        if !self.background_allowed(){return}let Some(p)=self.profile().filter(|p|!p.bot)else{return};let me=self.model.borrow().me;if me<=0{return}
        let on=self.background.borrow().opted;
        if !on&&profiles::list().unwrap_or_default().iter().filter(|x|!x.bot&&x.id!=p.id).filter(|x|profiles::background_notice(x,None).ok().and_then(|v|Consent::parse(&v)).is_some()).count()>=MAX_WORKERS{self.alert("Можно разрешить фоновые уведомления двум аккаунтам. Сначала отключи их в одном из уже выбранных профилей.");return}
        if !on&&!self.approve("Фоновые уведомления","Оставлять этот личный аккаунт подключённым при переключении в другой? До двух дополнительных сеансов. Память и трафик будут выше; только общий сигнал без текста, без автоматического прочтения и ответов.","Включить"){return}
        if !self.background_allowed()||self.profile().as_ref()!=Some(&p){return}
        let c=Consent{me,prefs:self.resume.borrow().notices.clone()};
        let value=if on{Value::Null}else{c.value()};if profiles::background_notice(&p,Some(&value)).is_err(){self.alert("Не удалось сохранить разрешение фонового аккаунта.");return}
        {let mut s=self.background.borrow_mut();s.opted=!on;s.cached=(!on).then_some(c);}
        self.background_sync();self.tray_sync();self.redraw();
    }
    pub(crate) unsafe fn background_tick(&self){
        if !self.background_allowed(){self.background_stop();self.tray_refresh(true);return}
        let mut changed=false;let mut popup_changed=false;let now=Instant::now();
        let retry={let mut s=self.background.borrow_mut();s.reap();s.waiting&&s.retired.is_empty()};if retry{self.background_sync();self.tray_sync();}
        {let mut s=self.background.borrow_mut();s.reap();for slot in &mut s.slots{
            if slot.popup.is_some_and(|at|!slot.consent.prefs.popup_time.alive(now.saturating_duration_since(at))){slot.popup=None;popup_changed=true;}
            let report={let r=slot.report.lock().unwrap_or_else(|e|e.into_inner());if *r==slot.last{continue}r.clone()};
            changed=true;
            if slot.toast.as_ref().is_some_and(|(_,keys)|keys.iter().any(|key|!report.eligible.contains(key))){if let Some((t,_))=slot.toast.take(){crate::toast_native::remove(&t);}popup_changed|=slot.popup.take().is_some();}
            let fresh=report.eligible.iter().filter(|k|!slot.seen.contains(k)).copied().collect::<BTreeSet<_>>();
            if !fresh.is_empty(){for k in &fresh{slot.seen.push_back(*k);}while slot.seen.len()>2048{slot.seen.pop_front();}
                if let Some((t,_))=slot.toast.take(){crate::toast_native::remove(&t);}
                let title=format!("Hadal · {}",notice_data::safe_text(&slot.profile.name,48));let body="Новое событие в другом аккаунте. Нажми, чтобы открыть профиль.";
                let mut shell=0;let visible=windows_sys::Win32::UI::Shell::SHQueryUserNotificationState(&mut shell)>=0&&shell==windows_sys::Win32::UI::Shell::QUNS_ACCEPTS_NOTIFICATIONS;
                popup_changed|=slot.popup.take().is_some();
                if let Ok(token)=profiles::mcp_nonce(){
                    let result=if slot.consent.prefs.system&&self.notice_registered(){
                        crate::toast_native::show(&token,&title,body,true,false)
                    }else{crate::toast_native::ResultKind::Unavailable};
                    if result!=crate::toast_native::ResultKind::Disabled{
                        slot.toast=Some((token,fresh));
                        if visible{slot.popup=Some(now);popup_changed=true;}
                    }
                }
            }
            slot.last=report;
        }}
        if popup_changed{self.notice_rebuild();}
        if changed{self.tray_refresh(true);if self.panel.open()&&self.panel.tab.get()==crate::settings::ACCOUNTS{self.redraw();}}
    }
    pub(crate) fn background_popup_faces(&self)->Vec<crate::notice::Face>{
        if !self.background_allowed(){return vec![]}
        let now=Instant::now();let Some(state)=self.background.try_borrow().ok()else{return vec![]};
        state.slots.iter().filter_map(|slot|{
            if !slot.consent.prefs.popup_time.alive(now.saturating_duration_since(slot.popup?)){return None}
            let (token,keys)=slot.toast.as_ref()?;
            Some(crate::notice::Face::background(token.clone(),format!("Hadal · {}",notice_data::safe_text(&slot.profile.name,48)),keys.len()))
        }).collect()
    }
    pub(crate) fn background_popup_clear(&self){if let Ok(mut state)=self.background.try_borrow_mut(){for slot in &mut state.slots{slot.popup=None;}}}
    pub(crate) fn background_popup_dismiss(&self,token:&str){if let Ok(mut state)=self.background.try_borrow_mut(){if let Some(slot)=state.slots.iter_mut().find(|s|s.toast.as_ref().is_some_and(|(t,_)|t==token)){slot.popup=None;slot.toast=None;crate::toast_native::remove(token);}}}
    pub(crate) unsafe fn background_open(&self,token:&str)->bool{
        if !self.background_allowed()||self.busy.get(){return false}
        let p={let mut s=self.background.borrow_mut();let Some(slot)=s.slots.iter_mut().find(|s|s.toast.as_ref().is_some_and(|(t,_)|t==token))else{return false};let report=slot.report.lock().unwrap_or_else(|e|e.into_inner());if !slot.toast.as_ref().is_some_and(|(_,keys)|keys.iter().all(|k|report.eligible.contains(k))){return false}slot.toast.take();slot.popup=None;slot.profile.clone()};
        crate::toast_native::remove(token);self.tray_restore();self.connect(p);true
    }
}

#[cfg(test)]mod tests{
    use super::*;
    fn chat()->Value{json!({"@type":"chat","id":9,"type":{"@type":"chatTypePrivate"},"has_protected_content":true,"notification_settings":{"use_default_mute_for":false,"mute_for":0}})}
    fn group(id:i64)->Value{json!({"@type":"updateNotificationGroup","notification_group_id":3,"chat_id":9,"notification_settings_chat_id":9,"total_count":1,"added_notifications":[{"id":id,"date":1,"is_silent":false,"type":{"@type":"notificationTypeNewMessage","message":{"id":id*100,"chat_id":9,"is_outgoing":false,"content":{"text":{"text":"never cross the worker boundary"}}}}}]})}
    #[test]fn snapshot_identity_and_removal(){let now=Instant::now();let p=Prefs::default();let mut f=Feed::default();f.event(&chat(),&p,0,now,false);f.event(&group(1),&p,0,now,true);assert!(f.reconcile(&p,0,now,|_|{}).is_empty());f.event(&json!({"@type":"updateActiveNotifications","groups":[{"id":3,"notifications":[{"id":2}]}]}),&p,0,now,false);f.event(&group(2),&p,0,now,true);f.event(&group(3),&p,0,now,false);f.event(&group(4),&p,0,now,true);assert_eq!(f.reconcile(&p,0,now,|_|{}),BTreeSet::from([(3,4)]));f.event(&json!({"@type":"updateNotificationGroup","notification_group_id":3,"removed_notification_ids":[4],"total_count":1}),&p,0,now,true);assert!(f.reconcile(&p,0,now,|_|{}).is_empty());f.event(&group(4),&p,0,now,true);assert!(f.reconcile(&p,0,now,|_|{}).is_empty());}
    #[test]fn pending_rules_mute_and_room_isolation(){let now=Instant::now();let p=Prefs::default();let mut f=Feed::default();f.event(&json!({"@type":"updateActiveNotifications","groups":[]}),&p,0,now,true);f.event(&group(1),&p,0,now,true);let mut req=vec![];assert!(f.reconcile(&p,0,now,|v|req.push(v)).is_empty());assert!(req.iter().any(|v|v["@type"]=="getChat"));f.event(&chat(),&p,0,now,true);assert_eq!(f.reconcile(&p,0,now,|_|{}).len(),1);let mut g=Feed::default();g.event(&chat(),&p,0,now,true);assert!(g.reconcile(&p,0,now,|_|{}).is_empty());f.event(&json!({"@type":"updateChatNotificationSettings","chat_id":9,"notification_settings":{"use_default_mute_for":false,"mute_for":200}}),&p,0,now,true);assert!(f.reconcile(&p,0,now,|_|{}).is_empty());}
    #[test]fn identity_lease_and_opt_in(){let a=db_lease("a");let b=db_lease("a");let c=db_lease("b");let _g=a.lock().unwrap();assert!(b.try_lock().is_err());assert!(c.try_lock().is_ok());assert!(Consent::parse(&Value::Null).is_none());let c=Consent{me:5,prefs:Prefs::default()};assert_eq!(Consent::parse(&c.value()),Some(c));assert!(!metadata_request(&json!({"@type":"viewMessages"})));assert!(!metadata_request(&json!({"@type":"sendMessage"})));assert!(!metadata_request(&json!({"@type":"downloadFile"})));assert!(metadata_request(&json!({"@type":"getChat"})));}
    #[test]fn quiet_hours_never_replay_and_updates_are_profile_scoped(){let now=Instant::now();let mut p=Prefs::default();p.quiet=notice_data::QuietHours::new(0,30);let mut f=Feed::default();f.event(&chat(),&p,5,now,true);f.event(&json!({"@type":"updateActiveNotifications","groups":[]}),&p,5,now,true);f.event(&group(1),&p,5,now,true);assert!(f.reconcile(&p,45,now,|_|{}).is_empty());f.event(&group(2),&p,45,now,true);assert_eq!(f.reconcile(&p,45,now,|_|{}),BTreeSet::from([(3,2)]));f.event(&json!({"@type":"updateChatReadInbox","chat_id":9,"last_read_inbox_message_id":200}),&p,45,now,true);assert!(f.reconcile(&p,45,now,|_|{}).is_empty());}
    #[test]
    #[ignore="requires explicit isolated Windows directory; no network"]
    fn consent_dpapi_isolated(){
        let path=std::env::var_os("HADAL_TEST_DIR").expect("isolated dir");let p=std::path::PathBuf::from(&path);assert!(p.is_absolute()&&!p.exists());std::fs::create_dir(&p).unwrap();std::env::set_var("LOCALAPPDATA",&path);
        let a=profiles::create("Тест A",false).unwrap();let b=profiles::create("Тест B",false).unwrap();assert!(Consent::parse(&profiles::background_notice(&a,None).unwrap()).is_none());
        let mut c=Consent{me:123,prefs:Prefs::default()};profiles::background_notice(&a,Some(&c.value())).unwrap();assert_eq!(Consent::parse(&profiles::background_notice(&a,None).unwrap()),Some(c.clone()));assert!(Consent::parse(&profiles::background_notice(&b,None).unwrap()).is_none());
        c.prefs.enabled=false;profiles::background_notice(&a,Some(&c.value())).unwrap();assert_eq!(Consent::parse(&profiles::background_notice(&a,None).unwrap()),Some(c));
        let root=p.join("Hadal");let ciphertext=std::fs::read(root.join(format!("{}.background-notice.dpapi",a.id))).unwrap();std::fs::write(root.join(format!("{}.background-notice.dpapi",b.id)),ciphertext).unwrap();assert!(profiles::background_notice(&b,None).is_err());
        profiles::background_notice(&a,Some(&Value::Null)).unwrap();assert!(Consent::parse(&profiles::background_notice(&a,None).unwrap()).is_none());
    }

}
