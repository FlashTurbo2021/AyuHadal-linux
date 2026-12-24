//! Windows-local MCP session state. The ledger is separate from periodic
//! resume checkpoints and every send transition is durably published first.
use crate::{bridge,profiles,mcp_scope::{self,Store,Route,Outcome,Early}};
use std::collections::BTreeSet;
use serde_json::Value;

pub struct PendingRoute{pub msg:bridge::Pending,pub route:Route,pub seq:String,pub phase:u8,pub regular:bool,pub body_hash:String,pub reviewed:bool}
#[derive(Default)]pub struct Session{pub profile:String,pub me:i64,pub store:Option<Store>,pub live:BTreeSet<String>,pub early:Early,pub pending:Option<PendingRoute>,pub help:Option<crate::work_ui::Help>,pub work_link:Option<crate::work_ui::LinkRequest>,#[cfg(test)]pub memory:bool}
impl Session{
    pub fn load(p:&profiles::Profile,me:i64,now:i64)->Self{let store=profiles::mcp_store(p,me,None).ok().and_then(|mut v|{let decoded=Store::decode(&v,&p.id,me);crate::config::clear_value(&mut v);decoded});let mut out=Self{profile:p.id.clone(),me,store,..Default::default()};if let Some(mut next)=out.store.clone(){let mut before=next.encode(&p.id,me);next.prune(now);let mut after=next.encode(&p.id,me);let changed=before!=after;crate::config::clear_value(&mut before);crate::config::clear_value(&mut after);if changed{let _=out.commit(p,next);}}out}
    pub fn ready(&self,p:&profiles::Profile,me:i64)->bool{self.profile==p.id&&self.me==me&&me>0&&self.store.is_some()}
    pub fn commit(&mut self,p:&profiles::Profile,next:Store)->Result<(),String>{if !self.ready(p,self.me){return Err("Журнал MCP недоступен.".into())}
        #[cfg(test)]if self.memory{self.store=Some(next);return Ok(())}
        let mut data=next.encode(&p.id,self.me);if Store::decode(&data,&p.id,self.me).is_none(){crate::config::clear_value(&mut data);return Err("Внутренние данные MCP не прошли проверку; отправка не выполнена.".into())}let saved=profiles::mcp_store(p,self.me,Some(&data));crate::config::clear_value(&mut data);match saved{Ok(_)=>{self.live.retain(|txn|next.rows.iter().any(|r|r.txn==*txn&&r.result==Outcome::Unknown));self.store=Some(next);Ok(())},Err(e)=>{self.store=None;self.live.clear();self.early=Early::default();Err(format!("Журнал MCP недоступен; отправки заблокированы: {e}"))}}
    }
    pub fn targets(&self)->Vec<profiles::Target>{self.store.as_ref().map_or_else(Vec::new,|s|s.grants.iter().map(|g|profiles::Target{alias:g.alias.clone(),chat:g.chat}).collect())}
    pub fn sweep(&mut self){if self.pending.as_ref().is_some_and(|p|p.msg.expired()){self.pending=None;}if self.help.as_ref().is_some_and(|h|std::time::Instant::now()>=h.until){self.help=None;}if self.work_link.as_ref().is_some_and(|h|std::time::Instant::now()>=h.until){self.work_link=None;}}
    pub fn status(&self,route:&str,key:&str,now:i64,question:bool)->Value{let row=self.store.as_ref().and_then(|s|s.find(route,key)).filter(|r|now>=r.created&&now<r.created.saturating_add(mcp_scope::RETENTION));if let Some(row)=row{if question&&!row.question{return serde_json::json!({"ok":false,"error":"Ключ не был создан инструментом вопроса."})}row.status(self.live.contains(&row.txn),now,question)}else{serde_json::json!({"ok":true,"state":"not_found","route":route})}}
    pub fn fail_before_enqueue(&mut self,p:&profiles::Profile,txn:&str)->Result<(),String>{let mut next=self.store.clone().ok_or("Журнал MCP недоступен.")?;let at=crate::date_ui::now().max(next.clock);let row=next.by_txn_mut(txn).ok_or("Запись MCP недоступна.")?;row.result=Outcome::Failed;row.checked=at.max(row.created);next.clock=at;self.live.remove(txn);self.commit(p,next)}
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
