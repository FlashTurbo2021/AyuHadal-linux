//! Portable serialization bounds and revocation ledger.
use serde_json::Value;
pub const MAX_TEMP_BYTES:u64=32*1024*1024;
pub const MAX_PROFILE_TEMP_BYTES:u64=512*1024*1024;
pub fn budget_allowed(sizes:impl IntoIterator<Item=u64>)->bool{let mut total=0u64;for size in sizes{if size>MAX_TEMP_BYTES{return false}total=total.saturating_add(size);if total>MAX_PROFILE_TEMP_BYTES{return false}}true}
pub fn auxiliary_fail_closed(fence:Option<&Value>,aux:Option<&Value>,separated:bool)->bool{
 let(Some(fence),Some(aux))=(fence,aux)else{return true};
 !fence.is_null()&&fence["pending"]!=false||aux.is_null()&&(separated||!fence.is_null())||!aux.is_null()&&!aux.is_object()
}
#[derive(Default,Debug)]
pub struct FenceLedger{pub aux:Option<u64>,pub bot:Option<u64>,pub pending:bool}
impl FenceLedger{
 pub fn restore(value:Option<&Value>,bot_profile:bool)->Self{match value{Some(v)if v.is_null()||v["pending"]==false=>Self::default(),_=>Self{aux:Some(0),bot:bot_profile.then_some(0),pending:true}}}
 pub fn mark(&mut self,generation:u64,aux:bool,bot:bool){if aux{self.aux=Some(generation)}if bot{self.bot=Some(generation)}self.pending=true;}
 pub fn complete(&mut self,aux:Option<u64>,bot:Option<u64>){if self.aux.zip(aux).is_some_and(|(r,s)|s>=r){self.aux=None}if self.bot.zip(bot).is_some_and(|(r,s)|s>=r){self.bot=None}}
 pub fn can_clear(&self)->bool{self.pending&&self.aux.is_none()&&self.bot.is_none()}
 pub fn outstanding_at(&self,g:u64)->bool{self.aux.is_some_and(|r|r<=g)||self.bot.is_some_and(|r|r<=g)}
 pub fn cleared(&mut self){debug_assert!(self.can_clear());self.pending=false;}
}
#[cfg(test)]mod tests{use super::*;use serde_json::json;
 #[test]fn quota(){assert!(budget_allowed([MAX_TEMP_BYTES;16]));assert!(!budget_allowed([MAX_TEMP_BYTES;17]));assert!(!budget_allowed([MAX_TEMP_BYTES+1]));}
 #[test]fn pending_marker_denies_old_data(){let a=json!({"rows":[1]});assert!(auxiliary_fail_closed(Some(&json!({"pending":true})),Some(&a),true));assert!(!auxiliary_fail_closed(Some(&json!({"pending":false})),Some(&a),true));assert!(auxiliary_fail_closed(None,Some(&a),true));}
 #[test]fn generations_and_failed_clear(){let mut f=FenceLedger::restore(Some(&json!({"pending":true})),true);f.mark(1,true,false);f.mark(3,true,true);f.complete(Some(1),Some(2));assert!(!f.can_clear());assert!(!f.outstanding_at(1));f.complete(Some(3),Some(3));assert!(f.can_clear()&&f.pending);f.mark(4,false,true);f.complete(None,Some(3));assert!(!f.can_clear());f.complete(None,Some(4));f.cleared();assert!(!f.pending);}
}
/// A charge is persisted before verification, so killing the client cannot
/// erase a wrong attempt. UTC rollback restarts a full bounded wait.
#[derive(Default,Clone,Copy,Debug,PartialEq,Eq)]
pub struct PinAttempt{pub failures:u8,pub at:i64,pub until:i64}
impl PinAttempt{
 pub fn delay(&self)->i64{if self.failures>=5{30}else if self.failures>0{1}else{0}}
 pub fn wait(&self,now:i64)->i64{if now<self.at{self.delay()}else{self.until.saturating_sub(now).clamp(0,self.delay())}}
 pub fn charged(&self,now:i64)->Self{let mut next=Self{failures:self.failures.saturating_add(1),at:now,until:now};next.until=now.saturating_add(next.delay());next}
}
#[cfg(test)]mod pin_tests{use super::*;#[test]fn attempts_survive_restart_and_rollback(){let mut s=PinAttempt::default();for t in 10..15{s=s.charged(t)}let loaded=PinAttempt{..s};assert_eq!(loaded.failures,5);assert_eq!(loaded.wait(14),30);assert_eq!(loaded.wait(15),29);assert_eq!(loaded.wait(3),30);assert_eq!(loaded.wait(44),0);assert_eq!(PinAttempt::default().wait(44),0);}}
#[derive(Clone,Debug,PartialEq,Eq)]
pub struct WorkPoint{pub view:crate::nav_data::View,pub task:String,pub at:i64,pub draft:bool}
pub fn work_points_packet(rows:&[WorkPoint])->Value{serde_json::json!(rows.iter().map(|p|serde_json::json!({"chat":p.view.key.chat,"topic":p.view.key.topic,"row":p.view.row,"y":p.view.y,"offset":p.view.offset,"latest":p.view.latest,"task":p.task,"at":p.at,"draft":p.draft})).collect::<Vec<_>>())}
pub fn work_points_load(v:&Value)->Vec<WorkPoint>{
 v.as_array().into_iter().flatten().take(32).filter_map(|r|{let chat=r["chat"].as_i64().filter(|id|*id!=0&&!crate::secret_data::is_secret(*id))?;let topic=i32::try_from(r["topic"].as_i64()?).ok()?;let task=r["task"].as_str()?.trim();if task.is_empty()||task.chars().count()>80||task.chars().any(char::is_control){return None}let key=crate::nav_data::Key{chat,topic};let latest=r["latest"]==true;let view=if latest{crate::nav_data::View::latest(key)}else{crate::nav_data::View{key,row:r["row"].as_i64().filter(|n|*n>0)?,y:r["y"].as_i64().unwrap_or(0).clamp(-100000,100000)as i32,offset:r["offset"].as_i64().unwrap_or(0).clamp(0,2000000)as i32,latest:false}};Some(WorkPoint{view,task:task.to_owned(),at:r["at"].as_i64().filter(|n|*n>0)?,draft:r["draft"]==true})}).collect()
}
#[cfg(test)]mod work_tests{use super::*;#[test]fn local_work_points_metadata_only(){let p=WorkPoint{view:crate::nav_data::View::latest(crate::nav_data::Key{chat:4,topic:1}),task:"Проект".into(),at:1,draft:true};let packet=work_points_packet(&[p.clone()]);assert_eq!(work_points_load(&packet),vec![p]);assert!(packet[0]["text"].is_null());let mut invalid=packet;invalid[0]["chat"]=serde_json::json!(crate::secret_data::chat_id(42).unwrap());assert!(work_points_load(&invalid).is_empty());}}


// Coalesce routine offline-cache/candidate refreshes. Actual deletions/edits,
// privacy fences and explicit durable checkpoints always bypass this gate.
#[derive(Default)]pub(crate) struct AuxWriteGate{last:Option<std::time::Instant>}
impl AuxWriteGate{
 pub(crate) fn delay_ms(&self,now:std::time::Instant,force:bool)->Option<u32>{
    if force{return None}
    // At most one background flush per minute. A new event never pushes
    // the deadline back. Drafts and revocations use independent paths.
    let left=std::time::Duration::from_secs(60).saturating_sub(now.saturating_duration_since(self.last?));
    (!left.is_zero()).then(||left.as_millis().max(1) as u32)
 }
 pub(crate) fn queued(&mut self,now:std::time::Instant){self.last=Some(now)}
}
#[cfg(test)]#[test]fn auxiliary_gate_blocks_only_routine_rewrites(){
    use std::time::{Instant,Duration};
    let at=Instant::now();
    let mut g=AuxWriteGate::default();
    assert_eq!(g.delay_ms(at,false),None);
    g.queued(at);
    for secs in 0..60 {
        let now=at+Duration::from_secs(secs);
        assert_eq!(g.delay_ms(now,false),Some((60-secs as u32)*1000));
        assert_eq!(g.delay_ms(now,true),None);
    }
    assert_eq!(g.delay_ms(at+Duration::from_secs(60),false),None);
}
