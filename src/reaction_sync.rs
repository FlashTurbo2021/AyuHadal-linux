//! Track the actual rendered message IDs, not the unread boundary. TDLib's
//! viewed-message tracker polls reactions on the recently viewed group/channel
//! messages. No local reaction count is invented, and read state is separate.
use serde_json::{json,Value};
use std::time::{Duration,Instant};
#[derive(Clone,Debug,PartialEq,Eq)]
pub struct Scope{pub profile:String,pub account:i64,pub chat:i64,pub topic:Value}
#[derive(Clone,Copy,Debug,PartialEq,Eq)]pub struct OpenOp{pub chat:i64,pub opening:bool,pub token:u64}
#[derive(Default)]pub struct OpenState{context:Option<(String,i64)>,desired:Option<i64>,opened:Option<i64>,pending:Option<OpenOp>,serial:u64,failures:u8,retry:Option<Instant>}
impl OpenState{
    pub fn plan(&mut self,profile:&str,account:i64,desired:Option<i64>,now:Instant)->Option<OpenOp>{
        let identity=(profile.to_owned(),account);if self.context.as_ref()!=Some(&identity){let serial=self.serial;*self=Self{context:Some(identity),serial,..Self::default()};}
        if self.desired!=desired{self.desired=desired;self.failures=0;self.retry=None;}
        if self.pending.is_some()||self.retry.is_some_and(|at|at>now){return None}
        if self.opened==self.desired{return None}
        let (chat,opening)=if let Some(old)=self.opened{(old,false)}else{(self.desired?,true)};
        self.serial=self.serial.wrapping_add(1).max(1);let op=OpenOp{chat,opening,token:self.serial};self.pending=Some(op);Some(op)
    }
    pub fn complete(&mut self,token:u64,ok:bool,closed_inaccessible:bool,now:Instant){let Some(op)=self.pending.filter(|p|p.token==token)else{return};self.pending=None;
        if ok||!op.opening&&closed_inaccessible{self.opened=if op.opening{Some(op.chat)}else{None};self.failures=0;self.retry=None;}else{self.failures=self.failures.saturating_add(1);self.retry=Some(now+Duration::from_secs(3u64.saturating_mul(1u64<<self.failures.saturating_sub(1).min(4))));}
    }
    pub fn is_open(&self,chat:i64)->bool{self.opened==Some(chat)&&self.desired==Some(chat)&&self.pending.is_none()}
}
#[derive(Default)]pub struct State{rendered:Option<(Scope,Vec<i64>)>,last:Option<(Scope,Vec<i64>,Instant)>,pub open:OpenState}
impl State{
    pub fn clear_frame(&mut self){self.rendered=None;}
    pub fn suspend(&mut self){self.last=None;}
    pub fn capture(&mut self,scope:Scope,ids:impl IntoIterator<Item=i64>){
        let mut v=Vec::new();for id in ids{if id>0&&!v.contains(&id){v.push(id);}if v.len()>=25{break}}
        self.rendered=Some((scope,v));
    }
    pub fn due(&self,scope:&Scope,now:Instant)->Option<Vec<i64>>{
        let (rendered,ids)=self.rendered.as_ref()?;if rendered!=scope||ids.is_empty(){return None}
        if let Some((old,seen,at))=&self.last{let age=now.saturating_duration_since(*at);if age<Duration::from_secs(2)||old==scope&&seen==ids&&age<Duration::from_secs(45){return None}}
        Some(ids.clone())
    }
    pub fn sent(&mut self,scope:Scope,ids:Vec<i64>,at:Instant){self.last=Some((scope,ids,at));}
}
/// TDLib 1.8.72: messageSourceOther registers viewed messages for its reaction
/// polling but, unlike history sources, does not mark the chat/read reactions
/// or increment a channel post's view counter. Only called for visible normal
/// messages in an already opened chat (never in ghost mode or when hidden).
pub fn open_request(op:OpenOp)->Value{json!({"@type":if op.opening{"openChat"}else{"closeChat"},"chat_id":op.chat,"@extra":{"op":"reaction_open_state","token":op.token,"chat":op.chat,"opening":op.opening}})}
pub fn request(chat:i64,ids:&[i64])->Value{json!({"@type":"viewMessages","chat_id":chat,"message_ids":ids,"source":{"@type":"messageSourceOther"},"force_read":false,"@extra":{"op":"reaction_view","chat":chat}})}
#[cfg(test)]mod tests{
    use super::*;
    fn scope(chat:i64)->Scope{Scope{profile:"fixture".into(),account:7,chat,topic:Value::Null}}
    #[test]fn visible_window_dedup_bounded_and_scope(){let mut s=State::default();let a=scope(-55);s.capture(a.clone(),[0,-1,3,3].into_iter().chain(4..99));let now=Instant::now();let ids=s.due(&a,now).unwrap();assert_eq!(ids.len(),25);assert_eq!(ids[0],3);assert!(s.due(&scope(-77),now).is_none());s.sent(a.clone(),ids,now);assert!(s.due(&a,now+Duration::from_secs(44)).is_none());assert!(s.due(&a,now+Duration::from_secs(45)).is_some());s.clear_frame();assert!(s.due(&a,now+Duration::from_secs(60)).is_none());}
    #[test]fn scroll_debounce_and_privacy_suspend(){let mut s=State::default();let a=scope(-55);let n=Instant::now();s.capture(a.clone(),[11,22]);s.sent(a.clone(),vec![11,22],n);s.capture(a.clone(),[22,33]);assert!(s.due(&a,n+Duration::from_secs(1)).is_none());assert_eq!(s.due(&a,n+Duration::from_secs(2)),Some(vec![22,33]));s.suspend();assert!(s.due(&a,n).is_some());}
    #[test]fn one_open_per_chat_even_on_f5_and_topic_switch(){let mut s=OpenState::default();let n=Instant::now();let a=s.plan("a",1,Some(-5),n).unwrap();assert!(a.opening);assert!(s.plan("a",1,Some(-5),n).is_none());s.complete(a.token,true,false,n);assert!(s.is_open(-5));for _ in 0..5{assert!(s.plan("a",1,Some(-5),n).is_none());}let close=s.plan("a",1,Some(-9),n).unwrap();assert!(!close.opening);assert_eq!(close.chat,-5);s.complete(close.token,true,false,n);let open=s.plan("a",1,Some(-9),n).unwrap();assert!(open.opening);s.complete(open.token,true,false,n);let ghost=s.plan("a",1,None,n).unwrap();assert!(!ghost.opening);s.complete(ghost.token,true,false,n);assert!(s.plan("a",1,None,n).is_none());}
    #[test]fn queue_failure_and_stale_ack_do_not_duplicate_open(){let mut s=OpenState::default();let n=Instant::now();let a=s.plan("a",1,Some(3),n).unwrap();s.complete(a.token+1,true,false,n);assert!(s.plan("a",1,Some(3),n).is_none());s.complete(a.token,false,false,n);assert!(s.plan("a",1,Some(3),n+Duration::from_secs(1)).is_none());let b=s.plan("a",1,Some(3),n+Duration::from_secs(3)).unwrap();s.complete(b.token,true,false,n);assert!(s.is_open(3));let c=s.plan("b",2,Some(3),n).unwrap();assert!(c.opening);assert_ne!(c.token,b.token);}
    #[test]fn repeated_correlated_failures_recover(){let mut s=OpenState::default();let n=Instant::now();let mut t=n;for wait in [3,6,12,24,48]{let op=s.plan("a",1,Some(3),t).unwrap();s.complete(op.token,false,false,t);assert!(s.plan("a",1,Some(3),t+Duration::from_secs(wait-1)).is_none());t+=Duration::from_secs(wait);}let op=s.plan("a",1,Some(3),t).unwrap();s.complete(op.token,true,false,t);assert!(s.is_open(3));}
    #[test]fn no_read_request(){let r=request(-55,&[11,22]);assert_eq!(r["@type"],"viewMessages");assert_eq!(r["source"]["@type"],"messageSourceOther");assert_eq!(r["force_read"],false);assert_eq!(r["message_ids"],json!([11,22]));}
}
