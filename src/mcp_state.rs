//! Windows-local MCP session state. The ledger is separate from periodic
//! resume checkpoints and every send transition is durably published first.
use crate::{bridge,profiles,mcp_scope::{self,Store,Route,Outcome,Early}};
use std::collections::BTreeSet;
use serde_json::Value;

pub struct PendingRoute{pub msg:bridge::Pending,pub route:Route,pub seq:String,pub phase:u8,pub regular:bool,pub body_hash:String,pub reviewed:bool}
pub const WRITTEN:u32=0x8000+206;
struct Job{revision:u64,store:Store,hwnd:isize}
pub(crate) struct Writer{send:Option<std::sync::mpsc::SyncSender<Job>>,done:std::sync::mpsc::Receiver<(u64,Result<(),String>)>,thread:Option<std::thread::JoinHandle<()>>}
impl Writer{
    fn new(profile:profiles::Profile,me:i64)->Result<Self,String>{
        let (send,recv)=std::sync::mpsc::sync_channel::<Job>(1);
        let (reply,done)=std::sync::mpsc::channel();
        let thread=std::thread::Builder::new().name("hadal-mcp-journal".into()).spawn(move||{
            while let Ok(job)=recv.recv(){
                let mut data=job.store.encode(&profile.id,me);
                let result=if Store::decode(&data,&profile.id,me).is_none(){Err("Внутренние данные MCP не прошли проверку.".into())}else{profiles::mcp_store(&profile,me,Some(&data)).map(|_|())};
                crate::config::clear_value(&mut data);
                if reply.send((job.revision,result)).is_err(){break}
                if job.hwnd!=0{unsafe{windows_sys::Win32::UI::WindowsAndMessaging::PostMessageW(job.hwnd as _,WRITTEN,0,0);}}
            }
        }).map_err(|_|"Не удалось запустить журнал MCP.")?;
        Ok(Self{send:Some(send),done,thread:Some(thread)})
    }
}
impl Drop for Writer{fn drop(&mut self){self.send.take();if let Some(h)=self.thread.take(){let _=h.join();}}}
/// The actual Telegram request remains in memory until its exact logical key
/// has been durably reserved. The durable ledger contains only metadata/hash.
pub struct PendingSend{pub msg:Option<bridge::Pending>,pub request:Value,pub route:Route,pub txn:String,pub profile:String,pub me:i64,pub revision:u64,pub cancelled:bool}
impl Drop for PendingSend{fn drop(&mut self){crate::config::clear_value(&mut self.request);}}
#[derive(Default)]pub struct Session{
    pub profile:String,pub me:i64,pub store:Option<Store>,pub live:BTreeSet<String>,pub early:Early,pub pending:Option<PendingRoute>,pub help:Option<crate::work_ui::Help>,pub work_link:Option<crate::work_ui::LinkRequest>,
    pub(crate) writer:Option<Writer>,pub(crate) revision:u64,pub(crate) durable:u64,pub(crate) inflight:Option<u64>,pub pending_send:Option<PendingSend>,pub confirmed:Vec<i64>,pub error:Option<String>,
    #[cfg(test)]pub memory:bool
}
impl Session{
    /// Startup worker may be cancelled or superseded; it must never publish
    /// a stale journal. The exact active session schedules pruning separately.
    pub(crate) fn load_readonly(p:&profiles::Profile,me:i64)->Self{let store=profiles::mcp_store(p,me,None).ok().and_then(|mut v|{let decoded=Store::decode(&v,&p.id,me);crate::config::clear_value(&mut v);decoded});Self{profile:p.id.clone(),me,store,..Default::default()}}
    pub(crate) fn prune_after_load(&mut self,p:&profiles::Profile,now:i64,hwnd:isize){if !self.ready(p,self.me){return}if let Some(mut next)=self.store.clone().filter(|s|now>0&&now>=s.clock&&(now!=s.clock||s.journal_prune_due(now))){next.prune(now);let _=self.begin_async(p,next,hwnd);}}
    pub fn load(p:&profiles::Profile,me:i64,now:i64)->Self{let mut out=Self::load_readonly(p,me);if let Some(mut next)=out.store.clone().filter(|s|now>0&&now>=s.clock&&(now!=s.clock||s.journal_prune_due(now))){next.prune(now);let _=out.commit(p,next);}out}
    pub fn ready(&self,p:&profiles::Profile,me:i64)->bool{self.profile==p.id&&self.me==me&&me>0&&self.store.is_some()}
    pub fn saving(&self)->bool{self.inflight.is_some()||self.revision!=self.durable&&self.store.is_some()}
    pub fn durable_revision(&self)->u64{self.durable}
    fn fail(&mut self,e:String)->String{let error=format!("Журнал MCP недоступен; отправки заблокированы: {e}");self.store=None;self.live.clear();self.early=Early::default();self.inflight=None;self.confirmed.clear();self.error=Some(error.clone());error}
    fn submit_latest(&mut self,profile:&profiles::Profile,hwnd:isize)->Result<(),String>{
        if self.inflight.is_some()||self.durable==self.revision{return Ok(())}
        #[cfg(test)]if self.memory{self.durable=self.revision;return Ok(())}
        if self.writer.is_none(){self.writer=Some(Writer::new(profile.clone(),self.me).map_err(|e|self.fail(e))?);}
        let Some(next)=self.store.as_ref()else{return Err("Журнал MCP недоступен.".into())};
        let revision=self.revision;
        if self.writer.as_ref().and_then(|w|w.send.as_ref()).is_none_or(|tx|tx.try_send(Job{revision,store:next.clone(),hwnd}).is_err()){return Err(self.fail("Очередь записи закрыта.".into()))}
        self.inflight=Some(revision);Ok(())
    }
    /// At most one durable write is in flight. Any intervening receipt
    /// mutations merge into the latest tentative snapshot; no unbounded
    /// queue of full journals, no external query observes tentative data.
    pub fn begin_async(&mut self,p:&profiles::Profile,mut next:Store,hwnd:isize)->Result<u64,String>{
        if !self.ready(p,self.me){return Err("Журнал MCP недоступен.".into())}
        next.invalidate_index();
        self.revision=self.revision.checked_add(1).ok_or("Предел поколения журнала.")?;
        self.live.retain(|txn|next.by_txn(txn).is_some_and(|r|r.result==Outcome::Unknown));self.store=Some(next);
        self.submit_latest(p,hwnd)?;Ok(self.revision)
    }
    /// Returns only once the writer has durably published the latest snapshot
    /// or failed closed. Used by explicit grant/revoke and actual retirement,
    /// never for routine delivery updates or the first send reservation.
    pub fn flush(&mut self,p:&profiles::Profile)->Result<(),String>{
        while self.saving(){
            if self.inflight.is_none(){self.submit_latest(p,0)?;continue}
            let result=self.writer.as_ref().ok_or("Журнал MCP недоступен.")?.done.recv().map_err(|_|"Поток журнала завершился.".to_owned());
            match result{Ok((revision,result))=>self.complete(p,revision,result,0)?,Err(e)=>return Err(self.fail(e))}
        }
        if self.store.is_none(){Err(self.error.clone().unwrap_or_else(||"Журнал недоступен.".into()))}else{Ok(())}
    }
    fn complete(&mut self,p:&profiles::Profile,revision:u64,result:Result<(),String>,hwnd:isize)->Result<(),String>{
        if self.inflight!=Some(revision){return Err(self.fail("Нарушена последовательность сохранения.".into()))}
        self.inflight=None;if let Err(e)=result{return Err(self.fail(e))}
        self.durable=revision;self.submit_latest(p,hwnd)
    }
    pub fn poll(&mut self,p:&profiles::Profile,hwnd:isize)->Result<(),String>{
        if self.inflight.is_none(){return Ok(())}
        let result=self.writer.as_ref().ok_or("Журнал MCP недоступен.")?.done.try_recv();
        match result{Ok((revision,result))=>self.complete(p,revision,result,hwnd),Err(std::sync::mpsc::TryRecvError::Empty)=>Ok(()),Err(std::sync::mpsc::TryRecvError::Disconnected)=>Err(self.fail("Поток журнала завершился.".into()))}
    }
    pub fn commit(&mut self,p:&profiles::Profile,next:Store)->Result<(),String>{if self.saving(){return Err("Дождись сохранения журнала MCP.".into())}self.begin_async(p,next,0)?;self.flush(p)}
    pub fn targets(&self)->Vec<profiles::Target>{self.store.as_ref().map_or_else(Vec::new,|s|s.grants.iter().map(|g|profiles::Target{alias:g.alias.clone(),chat:g.chat}).collect())}
    pub fn sweep(&mut self){if self.pending.as_ref().is_some_and(|p|p.msg.expired()){self.pending=None;}if self.help.as_ref().is_some_and(|h|std::time::Instant::now()>=h.until){self.help=None;}if self.work_link.as_ref().is_some_and(|h|std::time::Instant::now()>=h.until){self.work_link=None;}}
    pub fn status(&self,route:&str,key:&str,now:i64,question:bool)->Value{let row=self.store.as_ref().and_then(|s|s.find(route,key)).filter(|r|now>=r.created&&now<r.created.saturating_add(mcp_scope::RETENTION));if let Some(row)=row{if question&&!row.question{return serde_json::json!({"ok":false,"error":"Ключ не был создан инструментом вопроса."})}row.status(self.live.contains(&row.txn),now,question)}else{serde_json::json!({"ok":true,"state":"not_found","route":route})}}
    pub fn fail_before_enqueue(&mut self,p:&profiles::Profile,txn:&str,hwnd:isize)->Result<(),String>{let mut next=self.store.clone().ok_or("Журнал MCP недоступен.")?;let at=crate::date_ui::now().max(next.clock);let row=next.by_txn_mut(txn).ok_or("Запись MCP недоступна.")?;row.result=Outcome::Failed;row.checked=at.max(row.created);next.clock=at;self.live.remove(txn);self.begin_async(p,next,hwnd).map(|_|())}
}

/// Explicit capability copy with both Windows privacy markers written before
/// CF_UNICODETEXT. If registering/setting either marker fails, no plaintext is
/// copied. Never schedule an automatic clipboard clear (it could erase later
/// user data). Other third-party clipboard monitors remain outside our control.
pub unsafe fn copy_capability(hwnd:windows_sys::Win32::Foundation::HWND,token:&str)->Result<(),String>{
    use windows_sys::{core::w,Win32::{Foundation::{GlobalFree,HGLOBAL},System::{DataExchange::*,Memory::*}}};
    struct Block(HGLOBAL,bool);
    impl Drop for Block{fn drop(&mut self){if !self.0.is_null(){unsafe{if self.1{let n=GlobalSize(self.0);let ptr=GlobalLock(self.0).cast::<u8>();if !ptr.is_null(){for i in 0..n{std::ptr::write_volatile(ptr.add(i),0)}GlobalUnlock(self.0);}}GlobalFree(self.0);}}}}
    impl Block{unsafe fn allocate(n:usize,secret:bool)->Option<Self>{let h=GlobalAlloc(GMEM_MOVEABLE|GMEM_ZEROINIT,n);(!h.is_null()).then(||Self(h,secret))}unsafe fn transfer(&mut self,format:u32)->bool{if SetClipboardData(format,self.0).is_null(){false}else{self.0=std::ptr::null_mut();true}}}
    struct Close;impl Drop for Close{fn drop(&mut self){unsafe{CloseClipboard();}}}
    let unavailable="Буфер обмена не смог отключить историю и облачную синхронизацию ключа.";
    if hwnd.is_null()||!crate::mcp_scope::token(token){return Err(unavailable.into())}
    let history=RegisterClipboardFormatW(w!("CanIncludeInClipboardHistory"));let cloud=RegisterClipboardFormatW(w!("CanUploadToCloudClipboard"));if history==0||cloud==0||history==cloud{return Err(unavailable.into())}
    // Both marker blocks contain exactly a zero DWORD (GMEM_ZEROINIT).
    let mut exclude_history=Block::allocate(4,false).ok_or(unavailable)?;let mut exclude_cloud=Block::allocate(4,false).ok_or(unavailable)?;
    let mut secret=Block::allocate(65*2,true).ok_or(unavailable)?;let dst=GlobalLock(secret.0).cast::<u16>();if dst.is_null(){return Err(unavailable.into())}for (i,b) in token.bytes().enumerate(){*dst.add(i)=u16::from(b);}*dst.add(64)=0;GlobalUnlock(secret.0);
    if OpenClipboard(hwnd)==0{return Err(unavailable.into())}let _close=Close;if EmptyClipboard()==0{return Err(unavailable.into())}
    if !exclude_history.transfer(history)||!exclude_cloud.transfer(cloud){return Err(unavailable.into())}
    if !secret.transfer(13){return Err(unavailable.into())}Ok(())
}

#[cfg(test)]
mod ordered_writer_tests{
    use super::*;
    #[test]
    #[ignore="explicit Windows isolated DPAPI directory; no Telegram network"]
    fn real_coalesced_durable_reservation(){
        let path=std::env::var_os("HADAL_TEST_DIR").expect("isolated dir");let root=std::path::PathBuf::from(&path);assert!(root.is_absolute()&&!root.exists());std::fs::create_dir(&root).unwrap();std::env::set_var("LOCALAPPDATA",&path);
        let profile=profiles::create("MCP fixture",false).unwrap();let at=1_800_000_000;let mut s=Session::load(&profile,11,at);assert!(s.ready(&profile,11));
        let g=Route{handle:format!("route_{}","a".repeat(32)),alias:"Phone".into(),integration:"Fixture".into(),chat:22,kind:mcp_scope::Kind::Private(22),topic:0,topic_name:String::new(),chat_name:"Synthetic".into(),reply:false,until:at+mcp_scope::SCOPE_TTL,hash:"b".repeat(64)};
        let mut next=s.store.clone().unwrap();next.grants.push(g.clone());s.commit(&profile,next).unwrap();
        let txn="c".repeat(32);let fingerprint="d".repeat(64);let mut next=s.store.clone().unwrap();next.reserve(&g,"one",&txn,&fingerprint,false,at).unwrap();let rev=s.begin_async(&profile,next,0).unwrap();
        assert!(s.saving()&&s.durable_revision()<rev); // no publishable result or send before the ack
        let mut next=s.store.clone().unwrap();next.by_txn_mut(&txn).unwrap().temp=42;let interim=s.begin_async(&profile,next,0).unwrap();
        let mut next=s.store.clone().unwrap();let r=next.by_txn_mut(&txn).unwrap();r.result=Outcome::Sent;r.final_id=50;let final_rev=s.begin_async(&profile,next,0).unwrap();
        assert!(final_rev>interim&&interim>rev);s.flush(&profile).unwrap();assert_eq!(s.durable_revision(),final_rev);
        let stored=profiles::mcp_store(&profile,11,None).unwrap();let mut restored=Store::decode(&stored,&profile.id,11).unwrap();
        let row=restored.find(&g.handle,"one").unwrap();assert_eq!(row.result,Outcome::Sent);assert_eq!(row.final_id,50);
        assert!(restored.reserve(&g,"one",&"e".repeat(32),&fingerprint,false,at+1).is_err());
    }
}
