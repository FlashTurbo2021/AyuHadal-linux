//! Local network-cost rules; Windows reports real connection class, no IP,
//! Wi-Fi name or external network probe. Native WinRT query is off UI thread.
use super::*;
use crate::autoload_data::{Network,Kind,Category,Policy};
use serde_json::json;
use std::time::{Instant,Duration};
use std::sync::mpsc::{self,Receiver,TryRecvError};
use windows::{Networking::Connectivity::{NetworkInformation,NetworkConnectivityLevel,NetworkCostType},Win32::System::WinRT::{RoInitialize,RoUninitialize,RO_INIT_MULTITHREADED}};
pub const TIMER:usize=crate::timer_ids::AUTOLOAD_NETWORK;
pub struct State{
    pub policy:Policy,network:Network,queried:Option<Instant>,pending:Option<Receiver<Network>>,last_sent:Option<&'static str>,
}
impl Default for State{fn default()->Self{Self{policy:profiles::autoload_policy(),network:Network::Unknown,queried:None,pending:None,last_sent:None}}}
impl State{
    pub fn network(&self)->Network{if self.queried.is_some_and(|t|t.elapsed()<Duration::from_secs(10)){self.network}else{Network::Unknown}}
    pub fn limit(&self,kind:Kind,profile:&str,chat:i64)->u64{self.policy.limit(self.network(),kind,profile,chat)}
}
fn detect()->Network{
    unsafe{if RoInitialize(RO_INIT_MULTITHREADED).is_err(){return Network::Unknown}}
    struct Apartment;impl Drop for Apartment{fn drop(&mut self){unsafe{RoUninitialize();}}}let _a=Apartment;
    let Ok(profile)=NetworkInformation::GetInternetConnectionProfile()else{return Network::Unknown};
    match profile.GetNetworkConnectivityLevel(){Ok(NetworkConnectivityLevel::None|NetworkConnectivityLevel::LocalAccess)=>return Network::Offline,Ok(NetworkConnectivityLevel::InternetAccess)=>{},_=>return Network::Unknown}
    let Ok(cost)=profile.GetConnectionCost()else{return Network::Unknown};
    if cost.OverDataLimit().unwrap_or(true)||cost.BackgroundDataUsageRestricted().unwrap_or(true){return Network::OverLimit}
    if cost.Roaming().unwrap_or(true){return Network::Roaming}
    let mobile=profile.IsWwanConnectionProfile().unwrap_or(false);let wifi=profile.IsWlanConnectionProfile().unwrap_or(false);
    if mobile{return Network::Mobile}
    let unrestricted=cost.NetworkCostType().is_ok_and(|v|v==NetworkCostType::Unrestricted)&&!cost.ApproachingDataLimit().unwrap_or(true);
    if wifi{if unrestricted{Network::Wifi}else{Network::WifiMetered}}
    else if unrestricted{Network::Other}else{Network::Metered}
}
fn bytes(v:u64)->String{if v==0{"Выключено".into()}else if v<1048576{format!("{} КиБ",v/1024)}else{format!("{} МиБ",v/1048576)}}
impl App{
    pub fn autoload_context(&self,kind:Kind)->Option<(String,i64)>{
        let profile=self.profile()?;let model=self.model.try_borrow().ok()?;
        if self.locked.get()||model.stream||model.demo||!model.ready||self.preferences.get().build_quiet||kind==Kind::Avatar&&!self.preferences.get().effective_avatars()||kind!=Kind::Avatar&&!self.preferences.get().effective_thumbnails(){return None}
        if kind==Kind::Avatar{return Some((profile.id,0))}
        let chat=model.current_id().unwrap_or(0);
        if chat!=0&&model.selected().is_some_and(|c|c.private||c.real.as_ref().is_some_and(|d|d.kind=="secret")){return None}
        Some((profile.id,chat))
    }
    pub fn autoload_label(&self)->String{
        let f=self.files.borrow();format!("{} · только Hadal",f.autoload.network().label())
    }
    pub unsafe fn autoload_tick(&self){
        let old=self.files.borrow().autoload.network();
        {
            let mut f=self.files.borrow_mut();let s=&mut f.autoload;
            if let Some(rx)=s.pending.as_ref(){
                match rx.try_recv(){
                    Ok(n)=>{s.network=n;s.queried=Some(Instant::now());s.pending=None;},
                    Err(TryRecvError::Disconnected)=>{s.network=Network::Unknown;s.queried=Some(Instant::now());s.pending=None;},
                    Err(TryRecvError::Empty)=>{}
                }
            }
            if s.pending.is_none()&&s.queried.is_none_or(|t|t.elapsed()>=Duration::from_secs(3)){
                let (tx,rx)=mpsc::sync_channel(1);
                if std::thread::Builder::new().name("Hadal network class".into()).spawn(move||{let _=tx.send(detect());}).is_ok(){s.pending=Some(rx);}
            }
        }
        let (changed,tdtype)={let f=self.files.borrow();let s=&f.autoload;let n=s.network();(old!=n,n.td().filter(|v|s.last_sent!=Some(*v)))};
        if let Some(kind)=tdtype{
            if self.profile().is_some()&&self.send(json!({"@type":"setNetworkType","type":{"@type":kind},"@extra":{"op":"local_network_type"}})){
                self.files.borrow_mut().autoload.last_sent=Some(kind);
            }
        }
        self.autoload_enforce();
        if changed{self.redraw();}
    }
    pub unsafe fn autoload_settings(&self){
        if self.locked.get(){return}
        let current=self.files.borrow().autoload.policy.clone();let network=self.autoload_label();
        let (profile,chat,title)={let m=self.model.borrow();(self.profile(),m.current_id(),m.selected().map(|c|c.name.clone()).unwrap_or_default())};
        let g=self.geo.get();let x=g.s(g.side+30);let y=g.s(150);
        let mut choices=vec![(1,format!("Сейчас · {network}"))];
        for (i,c)in Category::ALL.into_iter().enumerate(){choices.push((10+i,c.label().into()));}
        if let (Some(p),Some(c))=(&profile,chat){choices.push((30,format!("{} · {title}",if current.blocked(&p.id,c){"Разрешить по общим правилам"}else{"Запретить автозагрузку для чата"})));}
        choices.push((40,"Сбросить локальные лимиты".into()));
        self.busy.set(true);let n=popup::show(self.hwnd,&choices,x,y);self.busy.set(self.locked.get());
        if n==0||n==1||self.locked.get(){return}
        let mut next=current;
        if (10..13).contains(&n){
            let c=Category::ALL[n-10];let items=Kind::ALL.into_iter().map(|k|(100+k.idx(),format!("{} · {}",k.label(),bytes(next.limits[c.idx()][k.idx()])))).collect::<Vec<_>>();
            self.busy.set(true);let selected=popup::show(self.hwnd,&items,x,y);self.busy.set(self.locked.get());
            let Some(kind)=selected.checked_sub(100).and_then(|i|Kind::ALL.get(i)).copied()else{return};
            let values=[0,128*1024,256*1024,512*1024,2*1024*1024,8*1024*1024,32*1024*1024,100*1024*1024];
            let size_items=values.iter().enumerate().filter(|(_,v)|**v<=kind.configurable_cap()).map(|(i,v)|(200+i,bytes(*v))).collect::<Vec<_>>();
            self.busy.set(true);let selected=popup::show(self.hwnd,&size_items,x,y);self.busy.set(self.locked.get());
            let Some(limit)=selected.checked_sub(200).and_then(|i|values.get(i)).copied()else{return};
            next.limits[c.idx()][kind.idx()]=limit;
            if c!=Category::Unmetered&&limit>0&&!self.approve("Разрешить лимитную автозагрузку?",&format!("{} · {} · {} на один файл. Это расходует трафик текущего ПК. Другие клиенты не изменятся.",c.label(),kind.label(),bytes(limit)),"Разрешить"){return}
        }else if n==30{
            let (Some(p),Some(c))=(profile,chat)else{return};
            if self.profile()!=Some(p.clone())||self.model.borrow().current_id()!=Some(c){return}
            let was=next.blocked(&p.id,c);if !next.block(&p.id,c,!was){self.alert("Лимит исключений исчерпан.");return}
        }else if n==40{
            if !self.approve("Сбросить правила?","Локальные настройки автозагрузки, включая исключения по чатам, вернутся к значениям по умолчанию.","Сбросить"){return}
            next=Policy::default();
        }else{return}
        if self.locked.get(){return}
        if let Err(e)=profiles::save_autoload_policy(&next){self.alert(&e);return}
        self.files.borrow_mut().autoload.policy=next;self.autoload_enforce();self.redraw();
    }
}
