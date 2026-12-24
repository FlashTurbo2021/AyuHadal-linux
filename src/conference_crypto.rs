//! Media-frame mailbox for TDLib's authenticated conference encrypt/decrypt API.
//! No key material or plaintext is sent to the Win32 UI, saved, or logged.
use crate::calls_data::{b64_decode,b64_encode};
use serde_json::{json,Value};
use std::{collections::BTreeMap,sync::{Arc,atomic::{AtomicBool,AtomicU64,AtomicUsize,Ordering},mpsc::{self,Receiver,SyncSender,TryRecvError}},time::{Duration,Instant}};
const MAX_FRAME:usize=4*1024*1024;
const MAX_IN_FLIGHT:usize=24;
const DEADLINE:Duration=Duration::from_millis(150);

fn wipe_bytes(v:&mut [u8]){for b in v{unsafe{std::ptr::write_volatile(b,0)}}}
fn wipe_json(v:&mut Value){match v{Value::String(s)=>unsafe{wipe_bytes(s.as_bytes_mut())},Value::Array(a)=>a.iter_mut().for_each(wipe_json),Value::Object(o)=>o.values_mut().for_each(wipe_json),_=>{}}}
struct Bytes(Vec<u8>);
impl Drop for Bytes{fn drop(&mut self){wipe_bytes(&mut self.0)}}
impl Bytes{fn take(mut self)->Vec<u8>{std::mem::take(&mut self.0)}}
struct Slot(Arc<Shared>);
impl Drop for Slot{fn drop(&mut self){self.0.in_flight.fetch_sub(1,Ordering::AcqRel);}}
struct Shared{active:AtomicU64,next:AtomicU64,closed:AtomicBool,in_flight:AtomicUsize}
impl Shared{
    fn seq(&self)->Option<u64>{self.next.fetch_update(Ordering::AcqRel,Ordering::Acquire,|n|n.checked_add(1)).ok().filter(|n|*n!=0)}
    fn slot(self:&Arc<Self>)->Option<Slot>{self.in_flight.fetch_update(Ordering::AcqRel,Ordering::Acquire,|n|(n<MAX_IN_FLIGHT).then_some(n+1)).ok().map(|_|Slot(self.clone()))}
}
struct Lease{state:Arc<Shared>,id:u64,group:i32}
impl Lease{
    fn valid(&self)->bool{!self.state.closed.load(Ordering::Acquire)&&self.state.active.load(Ordering::Acquire)==self.id}
    fn cancel(&self){let _=self.state.active.compare_exchange(self.id,0,Ordering::AcqRel,Ordering::Acquire);}
}
impl Drop for Lease{fn drop(&mut self){self.cancel();}}
struct Request{seq:u64,lease:Arc<Lease>,participant:Option<i64>,prefix:u32,data:Bytes,expires:Instant,reply:SyncSender<Option<Bytes>>,_slot:Slot}
struct Pending{lease:Arc<Lease>,expires:Instant,reply:SyncSender<Option<Bytes>>,_slot:Slot}
#[derive(Clone)]pub struct CryptoMailbox{state:Arc<Shared>,tx:SyncSender<Request>}
#[derive(Clone)]pub struct CryptoCall{lease:Arc<Lease>,tx:SyncSender<Request>}
pub struct CryptoWorker{state:Arc<Shared>,rx:Receiver<Request>,pending:BTreeMap<u64,Pending>}
pub fn channel()->(CryptoMailbox,CryptoWorker){let (tx,rx)=mpsc::sync_channel(MAX_IN_FLIGHT);let state=Arc::new(Shared{active:0.into(),next:1.into(),closed:false.into(),in_flight:0.into()});(CryptoMailbox{state:state.clone(),tx},CryptoWorker{state,rx,pending:BTreeMap::new()})}
impl CryptoMailbox{
    pub fn for_call(&self,group:i32)->Option<CryptoCall>{if group<=0||self.state.closed.load(Ordering::Acquire){return None}let id=self.state.seq()?;self.state.active.compare_exchange(0,id,Ordering::AcqRel,Ordering::Acquire).ok()?;let lease=Arc::new(Lease{state:self.state.clone(),group,id});if !lease.valid(){return None}Some(CryptoCall{lease,tx:self.tx.clone()})}
    /// Reject new requests and revoke the current generation on session retirement.
    pub fn close(&self){self.state.closed.store(true,Ordering::Release);self.state.active.store(0,Ordering::Release);}
}
impl CryptoCall{
    pub fn cancel(&self){self.lease.cancel();}
    pub fn crypt(&self,sender:Option<i64>,prefix:u32,data:&[u8])->Result<Vec<u8>,()>{
        if !self.lease.valid()||data.is_empty()||data.len()>MAX_FRAME||prefix as usize>data.len()||sender.is_some_and(|id|id<=0)||sender.is_some()&&prefix!=0{return Err(())}
        let seq=self.lease.state.seq().ok_or(())?;let slot=self.lease.state.slot().ok_or(())?;let expires=Instant::now()+DEADLINE;let (reply,rx)=mpsc::sync_channel(1);
        self.tx.try_send(Request{seq,lease:self.lease.clone(),participant:sender,prefix,data:Bytes(data.to_vec()),expires,reply,_slot:slot}).map_err(|_|())?;
        let remaining=expires.saturating_duration_since(Instant::now());let mut outcome=rx.recv_timeout(remaining).map_err(|_|())?.ok_or(())?;
        if !self.lease.valid()||Instant::now()>expires{wipe_bytes(&mut outcome.0);return Err(())}Ok(outcome.take())
    }
}
fn request_value(group:i32,participant:Option<i64>,prefix:u32,data:&[u8],seq:u64)->Value{
    let mut request=if let Some(user_id)=participant{json!({"@type":"decryptGroupCallData","group_call_id":group,"participant_id":{"@type":"messageSenderUser","user_id":user_id},"data_channel":null,"data":b64_encode(data)})}else{json!({"@type":"encryptGroupCallData","group_call_id":group,"data_channel":{"@type":"groupCallDataChannelMain"},"unencrypted_prefix_size":prefix,"data":b64_encode(data)})};
    request["@extra"]=json!({"op":"conference_crypto","seq":seq});request
}
impl CryptoWorker{
    pub fn active(&self)->bool{!self.state.closed.load(Ordering::Acquire)&&self.state.active.load(Ordering::Acquire)!=0}
    pub fn drain(&mut self,mut send:impl FnMut(&Value)){
        let now=Instant::now();self.pending.retain(|_,p|{let keep=p.lease.valid()&&p.expires>now;if !keep{let _=p.reply.try_send(None);}keep});
        for _ in 0..MAX_IN_FLIGHT{let r=match self.rx.try_recv(){Ok(v)=>v,Err(TryRecvError::Empty|TryRecvError::Disconnected)=>break};if !r.lease.valid()||r.expires<=Instant::now(){let _=r.reply.try_send(None);continue}
            let mut query=request_value(r.lease.group,r.participant,r.prefix,&r.data.0,r.seq);send(&query);wipe_json(&mut query);
            self.pending.insert(r.seq,Pending{lease:r.lease,expires:r.expires,reply:r.reply,_slot:r._slot});
        }
    }
    /// Consume every conference response, including stale or malformed responses, before UI dispatch.
    pub fn route(&mut self,v:&mut Value)->bool{
        if v["@extra"]["op"]!="conference_crypto"{return false}
        if let Some(seq)=v["@extra"]["seq"].as_u64(){if let Some(p)=self.pending.remove(&seq){let result=if p.lease.valid()&&p.expires>Instant::now()&&v["@type"]=="data"{v["data"].as_str().and_then(|s|b64_decode(s,MAX_FRAME)).filter(|b|!b.is_empty()).map(Bytes)}else{None};let _=p.reply.try_send(result);}}
        wipe_json(v);true
    }
}
impl Drop for CryptoWorker{fn drop(&mut self){self.state.closed.store(true,Ordering::Release);self.state.active.store(0,Ordering::Release);for (_,p) in std::mem::take(&mut self.pending){let _=p.reply.try_send(None);}while let Ok(r)=self.rx.try_recv(){let _=r.reply.try_send(None);}}}
#[cfg(test)]mod tests{
use super::*;
#[test]fn real_tdlib_wire_shape(){let a=request_value(42,None,2,&[1,2,3],9);assert_eq!(a["@type"],"encryptGroupCallData");assert_eq!(a["group_call_id"],42);assert_eq!(a["data_channel"]["@type"],"groupCallDataChannelMain");assert_eq!(a["unencrypted_prefix_size"],2);assert_eq!(a["data"],"AQID");let b=request_value(42,Some(12),0,&[1,2,3],10);assert_eq!(b["@type"],"decryptGroupCallData");assert_eq!(b["participant_id"]["user_id"],12);assert!(b["data_channel"].is_null());assert!(b["unencrypted_prefix_size"].is_null());}
fn pop(w:&mut CryptoWorker)->Value{let end=Instant::now()+Duration::from_secs(1);loop{let mut query=None;w.drain(|v|query=Some(v.clone()));if let Some(v)=query{return v}assert!(Instant::now()<end);std::thread::sleep(Duration::from_micros(100));}}
#[test]fn route_response_once_and_only_to_bound_call(){let (m,mut w)=channel();let c=m.for_call(42).unwrap();assert!(m.for_call(43).is_none());let call=c.clone();let h=std::thread::spawn(move||call.crypt(None,0,&[1,2,3]));let q=pop(&mut w);let mut v=json!({"@type":"data","data":"AgM=","@extra":q["@extra"]});assert!(w.route(&mut v));assert_eq!(v["data"],"\0\0\0\0");assert_eq!(h.join().unwrap(),Ok(vec![2,3]));c.cancel();assert!(c.crypt(None,0,&[1]).is_err());assert!(m.for_call(43).is_some());}
#[test]fn wrong_generation_and_failure_never_return_plaintext(){let (m,mut w)=channel();let c=m.for_call(7).unwrap();let job=c.clone();let h=std::thread::spawn(move||job.crypt(Some(8),0,&[9]));let q=pop(&mut w);c.cancel();let new=m.for_call(9).unwrap();let mut late=json!({"@type":"data","data":"CQ==","@extra":q["@extra"]});assert!(w.route(&mut late));assert!(h.join().unwrap().is_err());let job=new.clone();let h=std::thread::spawn(move||job.crypt(None,0,&[6]));let q=pop(&mut w);let mut failure=json!({"@type":"error","code":400,"message":"unauthenticated","@extra":q["@extra"]});assert!(w.route(&mut failure));assert!(h.join().unwrap().is_err());m.close();assert!(!w.active());assert!(new.crypt(None,0,&[1]).is_err());}
#[test]fn timeout_and_late_reply_are_discarded(){let (m,mut w)=channel();let c=m.for_call(71).unwrap();let job=c.clone();let h=std::thread::spawn(move||job.crypt(None,0,&[4]));let q=pop(&mut w);assert!(h.join().unwrap().is_err());let mut late=json!({"@type":"data","data":"BA==","@extra":q["@extra"]});assert!(w.route(&mut late));assert_eq!(late["data"],"\0\0\0\0");c.cancel();assert!(m.for_call(72).is_some());}
#[test]fn concurrent_frames_are_correlated_out_of_order(){let (m,mut w)=channel();let c=m.for_call(99).unwrap();let workers=(1..=8u8).map(|n|{let call=c.clone();(n,std::thread::spawn(move||call.crypt(None,0,&[n])))}).collect::<Vec<_>>();let deadline=Instant::now()+Duration::from_secs(1);let mut frames=vec![];while frames.len()<workers.len(){w.drain(|v|frames.push(v.clone()));assert!(Instant::now()<deadline);std::thread::sleep(Duration::from_micros(100));}for q in frames.into_iter().rev(){let raw=b64_decode(q["data"].as_str().unwrap(),1).unwrap();let mut reply=json!({"@type":"data","data":b64_encode(&[raw[0]+10]),"@extra":q["@extra"]});assert!(w.route(&mut reply));}for (n,job) in workers{assert_eq!(job.join().unwrap(),Ok(vec![n+10]));}}
#[test]fn invalid_bounds_fail_closed(){let (m,_w)=channel();assert!(m.for_call(0).is_none());let c=m.for_call(1).unwrap();assert!(c.crypt(None,1,&[]).is_err());assert!(c.crypt(Some(-1),0,&[1]).is_err());assert!(c.crypt(Some(1),1,&[1]).is_err());assert!(c.crypt(None,2,&[1]).is_err());}
}
